use std::cell::RefCell;
use windows::{
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::{PCWSTR, w},
};

const COMPACT_W: i32 = 300;
const COMPACT_H: i32 = 44;
const OPEN_W: i32 = 430;
const OPEN_H: i32 = 150;
const TOP: i32 = 10;

#[derive(Clone)]
struct Island {
    open: bool,
    width: i32,
    height: i32,
    ticks: u32,
    status: String,
}

thread_local! {
    static ISLAND: RefCell<Island> = RefCell::new(Island {
        open: false, width: COMPACT_W, height: COMPACT_H,
        ticks: 0, status: String::new(),
    });
}

fn color(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | ((g as u32) << 8) | ((b as u32) << 16))
}

unsafe fn fill(dc: HDC, rect: RECT, c: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(c);
        FillRect(dc, &rect, brush);
        let _ = DeleteObject(HGDIOBJ(brush.0));
    }
}

unsafe fn label(
    dc: HDC,
    text: &str,
    mut rect: RECT,
    size: i32,
    weight: i32,
    c: COLORREF,
    flags: DRAW_TEXT_FORMAT,
) {
    unsafe {
        let font = CreateFontW(
            -size,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        );
        let old = SelectObject(dc, HGDIOBJ(font.0));
        SetTextColor(dc, c);
        SetBkMode(dc, TRANSPARENT);
        let mut utf16: Vec<u16> = text.encode_utf16().collect();
        DrawTextW(dc, &mut utf16, &mut rect, flags);
        SelectObject(dc, old);
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
}

fn rect(l: i32, t: i32, r: i32, b: i32) -> RECT {
    RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    }
}

unsafe fn paint(hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let s = ISLAND.with(|v| v.borrow().clone());
        fill(dc, rect(0, 0, s.width, s.height), color(23, 25, 31));
        let accent = match s.status.as_str() {
            "Paused" => color(255, 187, 94),
            "Thinking" | "Working" => color(114, 170, 255),
            _ => color(89, 221, 169),
        };
        let active = matches!(s.status.as_str(), "Thinking" | "Working");
        for (i, base) in [7, 13, 9].into_iter().enumerate() {
            let wave = if active {
                ((s.ticks / 4 + i as u32 * 2) % 5) as i32 - 2
            } else {
                0
            };
            let height = base + wave * 2;
            let x = 15 + i as i32 * 5;
            fill(
                dc,
                rect(x, 22 - height / 2, x + 3, 22 + (height + 1) / 2),
                accent,
            );
        }
        label(
            dc,
            "DYNAMO",
            rect(34, 0, 112, 43),
            13,
            600,
            color(240, 242, 248),
            DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
        let summary = s.status.lines().next().unwrap_or("Ready");
        label(
            dc,
            summary,
            rect(112, 0, s.width - 28, 43),
            13,
            400,
            color(179, 190, 205),
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        label(
            dc,
            if s.open { "⌃" } else { "⌄" },
            rect(s.width - 27, 0, s.width - 8, 43),
            15,
            500,
            color(154, 166, 184),
            DT_SINGLELINE | DT_VCENTER | DT_CENTER,
        );
        if s.height > 100 {
            fill(dc, rect(18, 44, s.width - 18, 45), color(53, 58, 70));
            label(
                dc,
                "ACTIVITY",
                rect(19, 51, 160, 70),
                11,
                600,
                color(122, 145, 167),
                DT_SINGLELINE | DT_NOPREFIX,
            );
            label(
                dc,
                "×",
                rect(s.width - 42, 48, s.width - 15, 73),
                20,
                400,
                color(190, 199, 212),
                DT_SINGLELINE | DT_CENTER | DT_VCENTER,
            );
            let body = s.status.lines().take(3).collect::<Vec<_>>().join("\n");
            label(
                dc,
                &body,
                rect(19, 75, s.width - 19, 105),
                15,
                400,
                color(225, 230, 239),
                DT_WORDBREAK | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
            fill(dc, rect(19, 110, 137, 138), color(45, 51, 64));
            label(
                dc,
                "Open console",
                rect(19, 110, 137, 138),
                12,
                500,
                color(225, 230, 239),
                DT_SINGLELINE | DT_CENTER | DT_VCENTER,
            );
        }
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe fn resize(hwnd: HWND, width: i32, height: i32) {
    unsafe {
        let screen_width = GetSystemMetrics(SM_CXSCREEN);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            (screen_width - width) / 2,
            TOP,
            width,
            height,
            SWP_NOACTIVATE,
        );
        let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, 28, 28);
        if SetWindowRgn(hwnd, Some(region), true) == 0 {
            let _ = DeleteObject(HGDIOBJ(region.0));
        }
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                paint(hwnd);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONUP => {
                let x = (lp.0 & 0xffff) as i32;
                let y = ((lp.0 >> 16) & 0xffff) as i32;
                let (close, console) = ISLAND.with(|v| {
                    let mut s = v.borrow_mut();
                    if s.open && y >= 45 && x >= s.width - 50 {
                        (true, false)
                    } else if s.open && y >= 105 && x >= 15 && x <= 142 {
                        (false, true)
                    } else {
                        s.open = !s.open;
                        (false, false)
                    }
                });
                if close {
                    let _ = DestroyWindow(hwnd);
                } else if console {
                    open_console();
                } else {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_TIMER => {
                let (changed, width, height, refresh, pulse) = ISLAND.with(|v| {
                    let mut s = v.borrow_mut();
                    let tw = if s.open { OPEN_W } else { COMPACT_W };
                    let th = if s.open { OPEN_H } else { COMPACT_H };
                    let step = |n: i32, target: i32| n + (target - n).clamp(-20, 20);
                    let width = step(s.width, tw);
                    let height = step(s.height, th);
                    let changed = width != s.width || height != s.height;
                    s.width = width;
                    s.height = height;
                    s.ticks = s.ticks.wrapping_add(1);
                    (
                        changed,
                        width,
                        height,
                        s.ticks % 25 == 0,
                        s.ticks % 4 == 0 && matches!(s.status.as_str(), "Thinking" | "Working"),
                    )
                });
                if refresh {
                    let status = super::state::read_status();
                    let updated = ISLAND.with(|v| {
                        let mut s = v.borrow_mut();
                        if s.status == status {
                            false
                        } else {
                            s.status = status;
                            true
                        }
                    });
                    if updated {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
                if changed {
                    resize(hwnd, width, height);
                }
                if pulse {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = KillTimer(Some(hwnd), 1);
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

fn open_console() {
    use std::os::windows::process::CommandExt;
    if let Ok(executable) = std::env::current_exe() {
        let _ = std::process::Command::new(executable)
            .creation_flags(0x0000_0010) // CREATE_NEW_CONSOLE
            .spawn();
    }
}

pub(crate) fn run() -> anyhow::Result<()> {
    unsafe {
        if FindWindowW(w!("DynamoIslandWindow"), PCWSTR::null()).is_ok() {
            return Ok(());
        }
        ISLAND.with(|v| {
            let mut s = v.borrow_mut();
            s.open = false;
            s.width = COMPACT_W;
            s.height = COMPACT_H;
            s.ticks = 0;
            s.status = super::state::read_status();
        });
        let module = GetModuleHandleW(PCWSTR::null())?;
        let instance = HINSTANCE(module.0);
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("DynamoIslandWindow"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread().into());
        }
        let x = (GetSystemMetrics(SM_CXSCREEN) - COMPACT_W) / 2;
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("DynamoIslandWindow"),
            w!("Dynamo"),
            WS_POPUP,
            x,
            TOP,
            COMPACT_W,
            COMPACT_H,
            None,
            None,
            Some(instance),
            None,
        )?;
        resize(hwnd, COMPACT_W, COMPACT_H);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        if SetTimer(Some(hwnd), 1, 16, None) == 0 {
            let _ = DestroyWindow(hwnd);
            return Err(windows::core::Error::from_thread().into());
        }
        let mut msg = MSG::default();
        loop {
            let result = GetMessageW(&mut msg, None, 0, 0).0;
            if result == -1 {
                return Err(windows::core::Error::from_thread().into());
            }
            if result == 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Ok(())
    }
}
