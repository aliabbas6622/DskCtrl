//! Global user-input monitoring for stopping or pausing an active task.
//!
//! The hooks only observe input and always forward every event to the next
//! hook. They never synthesize or suppress keyboard or mouse input.

use anyhow::{Context, Result, bail};
use std::{
    cell::Cell,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    UI::WindowsAndMessaging::{
        CallNextHookEx, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLMHF_INJECTED, MSG,
        MSLLHOOKSTRUCT, PM_REMOVE, PeekMessageW, SetWindowsHookExW, UnhookWindowsHookEx,
        WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP,
        WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_QUIT,
        WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
    },
};

const VK_ESCAPE_CODE: u32 = 0x1b;
const ESCAPE_PAIR_WINDOW: Duration = Duration::from_secs(1);

static CALLBACK_STATE: OnceLock<AtomicPtr<HookState>> = OnceLock::new();

struct HookState {
    stop: AtomicBool,
    takeover: AtomicBool,
    suppress_takeover: AtomicUsize,
    active: AtomicBool,
    reset_escape: AtomicBool,
}

#[derive(Clone, Copy, Default)]
struct EscapeState {
    down: bool,
    last_press: Option<Instant>,
}

/// Observe user input during an active task.
///
/// The caller should check `stop_requested` before every action and
/// `takeover_requested` before issuing more model or tool work. A takeover is
/// sticky until `resume` is called after the user explicitly resumes.
pub(crate) struct TakeoverGuard {
    state: Arc<HookState>,
    worker: Option<JoinHandle<()>>,
}

thread_local! {
    // Low-level hook callbacks execute on the thread that installed the hooks.
    // Thread-local state avoids taking a lock in either time-sensitive callback.
    static ESCAPE_STATE: Cell<EscapeState> = const { Cell::new(EscapeState { down: false, last_press: None }) };
}

impl TakeoverGuard {
    /// Start global, non-swallowing keyboard and mouse hooks.
    pub(crate) fn start() -> Result<Self> {
        let state = Arc::new(HookState {
            stop: AtomicBool::new(false),
            takeover: AtomicBool::new(false),
            suppress_takeover: AtomicUsize::new(0),
            active: AtomicBool::new(true),
            reset_escape: AtomicBool::new(true),
        });
        let callback = CALLBACK_STATE.get_or_init(AtomicPtr::default);
        if !callback.load(Ordering::Acquire).is_null() {
            bail!("a DYNAMO user-input monitor is already active");
        }
        callback.store(Arc::as_ptr(&state).cast_mut(), Ordering::Release);

        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let worker_state = Arc::clone(&state);
        let worker = match thread::Builder::new()
            .name("dynamo-input-monitor".to_owned())
            .spawn(move || {
                let failure_state = Arc::clone(&worker_state);
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    monitor_thread(worker_state, ready_tx)
                }))
                .is_err()
                {
                    failure_state.stop.store(true, Ordering::SeqCst);
                    clear_callback_state();
                }
            }) {
            Ok(worker) => worker,
            Err(error) => {
                clear_callback_state();
                return Err(error).context("start DYNAMO user-input monitor");
            }
        };

        match ready_rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(message)) => {
                state.stop.store(true, Ordering::SeqCst);
                let _ = worker.join();
                clear_callback_state();
                bail!("cannot install DYNAMO input hooks: {message}");
            }
            Err(error) => {
                state.stop.store(true, Ordering::SeqCst);
                let _ = worker.join();
                clear_callback_state();
                return Err(error).context("input monitor stopped during startup");
            }
        }

        Ok(Self {
            state,
            worker: Some(worker),
        })
    }

    /// True after two distinct Escape presses within one second or a monitor failure.
    pub(crate) fn stop_requested(&self) -> bool {
        self.state.stop.load(Ordering::SeqCst)
    }

    /// True after user keyboard/mouse activity until the runner resumes.
    pub(crate) fn takeover_requested(&self) -> bool {
        self.state.takeover.load(Ordering::SeqCst)
    }

    /// Clear the pause state after the runner receives an explicit resume.
    pub(crate) fn resume(&self) -> Result<()> {
        if self.stop_requested() {
            bail!("DYNAMO was stopped; start a new task to continue");
        }
        self.state.reset_escape.store(true, Ordering::Release);
        self.state.takeover.store(false, Ordering::SeqCst);
        Ok(())
    }

    /// Ignore takeover events while DYNAMO waits for its own console input.
    /// The double-Escape stop remains active inside the returned scope.
    pub(crate) fn allow_console_input(&self) -> ConsoleInputGuard<'_> {
        self.state.suppress_takeover.fetch_add(1, Ordering::SeqCst);
        ConsoleInputGuard { state: &self.state }
    }
}

impl Drop for TakeoverGuard {
    fn drop(&mut self) {
        self.state.active.store(false, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        clear_callback_state();
    }
}

/// Scoped opt-out from takeover detection for local confirmation prompts.
pub(crate) struct ConsoleInputGuard<'a> {
    state: &'a HookState,
}

impl Drop for ConsoleInputGuard<'_> {
    fn drop(&mut self) {
        self.state.suppress_takeover.fetch_sub(1, Ordering::SeqCst);
    }
}

fn monitor_thread(state: Arc<HookState>, ready: mpsc::SyncSender<std::result::Result<(), String>>) {
    let keyboard = match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), None, 0) }
    {
        Ok(hook) => hook,
        Err(error) => {
            state.stop.store(true, Ordering::SeqCst);
            let _ = ready.send(Err(error.to_string()));
            clear_callback_state();
            return;
        }
    };
    let mouse = match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), None, 0) } {
        Ok(hook) => hook,
        Err(error) => {
            let _ = unsafe { UnhookWindowsHookEx(keyboard) };
            state.stop.store(true, Ordering::SeqCst);
            let _ = ready.send(Err(error.to_string()));
            clear_callback_state();
            return;
        }
    };

    let mut message = MSG::default();
    let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) };
    if ready.send(Ok(())).is_err() {
        let _ = unsafe { UnhookWindowsHookEx(mouse) };
        let _ = unsafe { UnhookWindowsHookEx(keyboard) };
        clear_callback_state();
        return;
    }

    while state.active.load(Ordering::SeqCst) {
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.0 != 0 {
            if message.message == WM_QUIT {
                state.active.store(false, Ordering::SeqCst);
                break;
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    let keyboard_unhooked = unsafe { UnhookWindowsHookEx(keyboard) }.is_ok();
    let mouse_unhooked = unsafe { UnhookWindowsHookEx(mouse) }.is_ok();
    if !keyboard_unhooked || !mouse_unhooked {
        state.stop.store(true, Ordering::SeqCst);
    }
    clear_callback_state();
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let message = wparam.0 as u32;
        // SAFETY: Windows supplies a KBDLLHOOKSTRUCT for keyboard-hook events.
        let key = unsafe { *(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if let Some(state) = callback_state() {
            // SAFETY: monitor and guard keep the state alive until hooks are
            // removed and the worker has joined.
            let state = unsafe { &*state };
            if key.flags.contains(LLKHF_INJECTED) {
                return unsafe { CallNextHookEx(None, code, wparam, lparam) };
            }
            let mut mark_takeover = false;
            if state.reset_escape.swap(false, Ordering::AcqRel) {
                ESCAPE_STATE.with(|escape| escape.set(EscapeState::default()));
            }
            ESCAPE_STATE.with(|escape_state| {
                let mut escape = escape_state.get();
                if message == WM_KEYUP || message == WM_SYSKEYUP {
                    if key.vkCode == VK_ESCAPE_CODE {
                        escape.down = false;
                    }
                } else if message == WM_KEYDOWN || message == WM_SYSKEYDOWN {
                    if key.vkCode == VK_ESCAPE_CODE {
                        if !escape.down {
                            let now = Instant::now();
                            if escape
                                .last_press
                                .is_some_and(|last| now.duration_since(last) <= ESCAPE_PAIR_WINDOW)
                            {
                                state.stop.store(true, Ordering::SeqCst);
                                escape.last_press = None;
                            } else {
                                escape.last_press = Some(now);
                            }
                            escape.down = true;
                        }
                    } else {
                        mark_takeover = true;
                    }
                }
                escape_state.set(escape);
            });
            if mark_takeover && state.suppress_takeover.load(Ordering::SeqCst) == 0 {
                state.takeover.store(true, Ordering::SeqCst);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let message = wparam.0 as u32;
        // SAFETY: Windows supplies an MSLLHOOKSTRUCT for mouse-hook events.
        let mouse = unsafe { *(lparam.0 as *const MSLLHOOKSTRUCT) };
        if matches!(
            message,
            WM_MOUSEMOVE
                | WM_LBUTTONDOWN
                | WM_LBUTTONUP
                | WM_RBUTTONDOWN
                | WM_RBUTTONUP
                | WM_MBUTTONDOWN
                | WM_MBUTTONUP
                | WM_XBUTTONDOWN
                | WM_XBUTTONUP
                | WM_MOUSEWHEEL
                | WM_MOUSEHWHEEL
        ) && mouse.flags & LLMHF_INJECTED == 0
            && let Some(state) = callback_state()
        {
            // SAFETY: monitor and guard keep the state alive until hooks are
            // removed and the worker has joined.
            let state = unsafe { &*state };
            if state.suppress_takeover.load(Ordering::SeqCst) == 0 {
                state.takeover.store(true, Ordering::SeqCst);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn callback_state() -> Option<*const HookState> {
    let state = CALLBACK_STATE
        .get_or_init(AtomicPtr::default)
        .load(Ordering::Acquire);
    (!state.is_null()).then_some(state.cast_const())
}

fn clear_callback_state() {
    if let Some(slot) = CALLBACK_STATE.get() {
        slot.store(std::ptr::null_mut(), Ordering::Release);
    }
}
