//! Guarded Windows pointer and keyboard automation via Win32 `SendInput`.
//!
//! Safety guarantees inspired by Freefall/OpenDive:
//! - Every coordinate is clamped inside the primary screen bounds.
//! - Every multi-step drag polls `TakeoverGuard` (double-Esc stop and real-user
//!   mouse/keyboard takeover) and releases held buttons on any exit via `Drop`.
//! - Synthesized events carry Windows' injected flag, so `TakeoverGuard` does
//!   not confuse DYNAMO's own pointer motion with user takeover.
//! - Dangerous system hotkeys (`alt+f4`, `win+*`, `ctrl+alt+del`) are refused.

use super::TakeoverGuard;
use anyhow::{Context, Result, bail, ensure};
use std::{thread, time::Duration};
use windows::Win32::{
    Foundation::RECT,
    UI::{
        Input::KeyboardAndMouse::{
            INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
            KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
            MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEINPUT, SendInput,
            VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
            VK_LEFT, VK_MENU, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
        },
        WindowsAndMessaging::{
            GetForegroundWindow, GetSystemMetrics, GetWindowRect, GetWindowTextW, SM_CXSCREEN,
            SM_CYSCREEN,
        },
    },
};

const MAX_STROKES: usize = 32;
const MAX_POINTS_PER_STROKE: usize = 64;
const MAX_TOTAL_POINTS: usize = 256;
const MAX_TEXT_CHARS: usize = 500;

/// Guaranteed mouse-button release if a drag aborts, errors, or is stopped.
struct MouseButtonGuard(bool);

impl MouseButtonGuard {
    fn pressed() -> Self {
        Self(true)
    }
    fn release(&mut self) {
        if self.0 {
            send_mouse_flag(MOUSEEVENTF_LEFTUP);
            self.0 = false;
        }
    }
}

impl Drop for MouseButtonGuard {
    fn drop(&mut self) {
        self.release();
    }
}

/// Return the screen bounds of the foreground window plus the primary screen size.
pub(crate) fn foreground_rect_summary() -> Result<String> {
    let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1);
    let screen_h = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1);
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return Ok(format!(
            "screen={screen_w}x{screen_h}; foreground_window=none"
        ));
    }
    let mut rect = RECT::default();
    let ok = unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok();
    let mut buf = [0u16; 256];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
    let title = String::from_utf16_lossy(&buf[..len.min(buf.len())]);
    if !ok {
        return Ok(format!(
            "screen={screen_w}x{screen_h}; window=\"{}\"; rect=unavailable",
            title.trim()
        ));
    }
    let w = (rect.right - rect.left).max(0);
    let h = (rect.bottom - rect.top).max(0);
    // Estimate a safe central canvas area (skips top ribbon/title bar and bottom status bar).
    let canvas_left = rect.left + (w / 6);
    let canvas_top = rect.top + (h / 4).max(160);
    let canvas_right = rect.right - (w / 6);
    let canvas_bottom = rect.bottom - (h / 8).max(60);
    Ok(format!(
        "screen={screen_w}x{screen_h}; window=\"{}\"; rect=[left={},top={},right={},bottom={}] ({w}x{h}); safe_canvas=[left={canvas_left},top={canvas_top},right={canvas_right},bottom={canvas_bottom}]",
        title.trim(),
        rect.left,
        rect.top,
        rect.right,
        rect.bottom,
    ))
}

pub(crate) fn pointer_click(
    control: &TakeoverGuard,
    x: i32,
    y: i32,
    button: &str,
) -> Result<String> {
    check_control(control)?;
    let (cx, cy) = clamp_to_screen(x, y);
    move_abs(cx, cy);
    thread::sleep(Duration::from_millis(20));
    check_control(control)?;
    match button.trim().to_ascii_lowercase().as_str() {
        "left" | "" => {
            send_mouse_flag(MOUSEEVENTF_LEFTDOWN);
            thread::sleep(Duration::from_millis(25));
            send_mouse_flag(MOUSEEVENTF_LEFTUP);
        }
        "right" => {
            send_mouse_flag(MOUSEEVENTF_RIGHTDOWN);
            thread::sleep(Duration::from_millis(25));
            send_mouse_flag(MOUSEEVENTF_RIGHTUP);
        }
        "double" => {
            for _ in 0..2 {
                send_mouse_flag(MOUSEEVENTF_LEFTDOWN);
                thread::sleep(Duration::from_millis(20));
                send_mouse_flag(MOUSEEVENTF_LEFTUP);
                thread::sleep(Duration::from_millis(40));
            }
        }
        other => bail!("unsupported mouse button {other:?}; use left, right, or double"),
    }
    Ok(format!("Clicked {button} at ({cx}, {cy})."))
}

pub(crate) fn pointer_drag(
    control: &TakeoverGuard,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
) -> Result<String> {
    draw_strokes(control, &[vec![(x1, y1), (x2, y2)]])
}

/// Draw one or more continuous polylines using interpolated left-button drags.
pub(crate) fn draw_strokes(control: &TakeoverGuard, strokes: &[Vec<(i32, i32)>]) -> Result<String> {
    ensure!(!strokes.is_empty(), "strokes cannot be empty");
    ensure!(
        strokes.len() <= MAX_STROKES,
        "at most {MAX_STROKES} strokes are allowed per call"
    );
    let mut total_points = 0usize;
    for stroke in strokes {
        ensure!(
            stroke.len() >= 2 && stroke.len() <= MAX_POINTS_PER_STROKE,
            "each stroke must contain 2 to {MAX_POINTS_PER_STROKE} points"
        );
        total_points += stroke.len();
    }
    ensure!(
        total_points <= MAX_TOTAL_POINTS,
        "at most {MAX_TOTAL_POINTS} total points are allowed per call"
    );

    let mut segments_drawn = 0usize;
    for stroke in strokes {
        check_control(control)?;
        let (sx, sy) = clamp_to_screen(stroke[0].0, stroke[0].1);
        move_abs(sx, sy);
        thread::sleep(Duration::from_millis(25));
        check_control(control)?;

        send_mouse_flag(MOUSEEVENTF_LEFTDOWN);
        let mut guard = MouseButtonGuard::pressed();
        thread::sleep(Duration::from_millis(20));

        let mut prev = (sx, sy);
        for &(tx, ty) in &stroke[1..] {
            let (ex, ey) = clamp_to_screen(tx, ty);
            let dist = (((ex - prev.0) as f64).hypot((ey - prev.1) as f64)).max(1.0);
            let steps = ((dist / 12.0).ceil() as usize).clamp(4, 48);
            for step in 1..=steps {
                check_control(control)?;
                let t = step as f64 / steps as f64;
                let ix = (prev.0 as f64 + (ex - prev.0) as f64 * t).round() as i32;
                let iy = (prev.1 as f64 + (ey - prev.1) as f64 * t).round() as i32;
                move_abs(ix, iy);
                thread::sleep(Duration::from_millis(4));
            }
            prev = (ex, ey);
            segments_drawn += 1;
        }
        thread::sleep(Duration::from_millis(20));
        guard.release();
        thread::sleep(Duration::from_millis(30));
    }

    Ok(format!(
        "Drew {} stroke(s) ({segments_drawn} segment(s)).",
        strokes.len()
    ))
}

pub(crate) fn type_text(control: &TakeoverGuard, text: &str) -> Result<String> {
    ensure!(!text.is_empty(), "text cannot be empty");
    ensure!(
        text.chars().count() <= MAX_TEXT_CHARS,
        "text exceeds {MAX_TEXT_CHARS} characters"
    );
    ensure!(
        !text.chars().any(|c| c.is_control() && c != '\n' && c != '\t'),
        "control characters are not allowed in type_text"
    );
    let mut inputs = Vec::with_capacity(text.encode_utf16().count() * 2);
    for ch in text.chars() {
        check_control(control)?;
        if ch == '\n' {
            send_vk_tap(VK_RETURN);
            continue;
        }
        if ch == '\t' {
            send_vk_tap(VK_TAB);
            continue;
        }
        let mut units = [0u16; 2];
        for &unit in ch.encode_utf16(&mut units).iter() {
            inputs.push(unicode_key_input(unit, false));
            inputs.push(unicode_key_input(unit, true));
        }
    }
    if !inputs.is_empty() {
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        ensure!(
            sent as usize == inputs.len(),
            "SendInput injected {sent} of {} keyboard events",
            inputs.len()
        );
    }
    Ok(format!("Typed {} character(s).", text.chars().count()))
}

pub(crate) fn press_combo(control: &TakeoverGuard, combo: &str) -> Result<String> {
    check_control(control)?;
    let normalized = combo.trim().to_ascii_lowercase();
    ensure!(!normalized.is_empty(), "key combo cannot be empty");
    // Block dangerous OS shortcuts.
    if matches!(
        normalized.as_str(),
        "alt+f4" | "ctrl+alt+del" | "ctrl+alt+delete" | "ctrl+shift+esc"
    ) || normalized.starts_with("win+")
        || normalized == "win"
    {
        bail!("refused blocked system hotkey: {combo}");
    }
    let parts = normalized
        .split('+')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>();
    ensure!(
        !parts.is_empty() && parts.len() <= 3,
        "key combo must have 1 to 3 keys"
    );

    let mut modifiers = Vec::new();
    let mut main_key = None;
    for part in parts {
        match part {
            "ctrl" | "control" => modifiers.push(VK_CONTROL),
            "alt" => modifiers.push(VK_MENU),
            "shift" => modifiers.push(VK_SHIFT),
            other => {
                ensure!(
                    main_key.is_none(),
                    "key combo can include only one non-modifier key"
                );
                main_key = Some(parse_vk(other)?);
            }
        }
    }
    let main = main_key.context("key combo has no main key")?;
    for &m in &modifiers {
        send_vk(m, false);
    }
    thread::sleep(Duration::from_millis(15));
    send_vk_tap(main);
    thread::sleep(Duration::from_millis(15));
    for &m in modifiers.iter().rev() {
        send_vk(m, true);
    }
    Ok(format!("Pressed key combo: {combo}"))
}

fn check_control(control: &TakeoverGuard) -> Result<()> {
    ensure!(
        !control.stop_requested(),
        "task stopped by user (Escape pressed twice)"
    );
    ensure!(
        !control.takeover_requested(),
        "task paused because you used the keyboard or moved the mouse"
    );
    Ok(())
}

fn clamp_to_screen(x: i32, y: i32) -> (i32, i32) {
    let w = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1);
    let h = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1);
    (x.clamp(0, w - 1), y.clamp(0, h - 1))
}

fn move_abs(x: i32, y: i32) {
    let w = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1) as f64;
    let h = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1) as f64;
    let dx = ((x as f64 * 65535.0) / (w - 1.0).max(1.0)).round() as i32;
    let dy = ((y as f64 * 65535.0) / (h - 1.0).max(1.0)).round() as i32;
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        let _ = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

fn send_mouse_flag(flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        let _ = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

fn unicode_key_input(unit: u16, key_up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: unit,
                dwFlags: if key_up {
                    KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
                } else {
                    KEYEVENTF_UNICODE
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_vk(vk: VIRTUAL_KEY, key_up: bool) {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if key_up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        let _ = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

fn send_vk_tap(vk: VIRTUAL_KEY) {
    send_vk(vk, false);
    thread::sleep(Duration::from_millis(12));
    send_vk(vk, true);
}

fn parse_vk(name: &str) -> Result<VIRTUAL_KEY> {
    if name.len() == 1 {
        let b = name.as_bytes()[0];
        if b.is_ascii_alphanumeric() {
            return Ok(VIRTUAL_KEY(b.to_ascii_uppercase() as u16));
        }
    }
    let vk = match name {
        "enter" | "return" => VK_RETURN,
        "tab" => VK_TAB,
        "esc" | "escape" => VK_ESCAPE,
        "space" => VK_SPACE,
        "backspace" | "back" => VK_BACK,
        "delete" | "del" => VK_DELETE,
        "up" => VK_UP,
        "down" => VK_DOWN,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "home" => VK_HOME,
        "end" => VK_END,
        other => bail!("unsupported key name {other:?}"),
    };
    Ok(vk)
}
