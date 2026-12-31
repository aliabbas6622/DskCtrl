use std::cell::RefCell;
use windows::{
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
                SetThreadDpiAwarenessContext,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

const DOT_W: i32 = 22;
const DOT_H: i32 = 22;
const COMPACT_W: i32 = 270;
const COMPACT_H: i32 = 44;
const OPEN_W: i32 = 410;
const OPEN_H: i32 = 154;
const TRANSCRIPT_H: i32 = 26;
const SHOW_ISLAND: u32 = WM_APP + 10;

#[derive(Clone)]
struct Island {
    open: bool,
    idle_ticks: u32,
    width: i32,
    height: i32,
    ticks: u32,
    status: String,
    transcript: String,
    dpi: u32,
}
thread_local! {
    static ISLAND: RefCell<Island> = RefCell::new(Island {
        open: false, idle_ticks: 0, width: DOT_W, height: DOT_H,
        ticks: 0, status: String::new(), transcript: String::new(), dpi: 96,
    });
}

fn color(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | ((g as u32) << 8) | ((b as u32) << 16))
}
fn rect(l: i32, t: i32, r: i32, b: i32) -> RECT {
    RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    }
}
fn scale(n: i32, dpi: u32) -> i32 {
    (n as f32 * dpi as f32 / 96.0).round() as i32
}
thread_local! {
    static LABEL_MASKS: RefCell<std::collections::HashMap<(String, i32, i32, i32, i32, u32, u32), Vec<u8>>> =
        RefCell::new(std::collections::HashMap::new());
}

/// Rasterize grayscale text at twice the destination resolution.
unsafe fn label_mask(
    text: &str,
    width: i32,
    height: i32,
    size: i32,
    weight: i32,
    flags: DRAW_TEXT_FORMAT,
    dpi: u32,
) -> Option<Vec<u8>> {
    unsafe {
        const SS: i32 = 2;
        let w = width * SS;
        let h = height * SS;
        let dc = CreateCompatibleDC(None);
        if dc.0.is_null() {
            return None;
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB.0;
        let mut bits = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(dc);
            return None;
        };
        std::ptr::write_bytes(bits.cast::<u8>(), 0, (w * h * 4) as usize);
        let old_bitmap = SelectObject(dc, HGDIOBJ(bitmap.0));
        let font = CreateFontW(
            -scale(size, dpi) * SS,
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
            ANTIALIASED_QUALITY,
            0,
            w!("Segoe UI"),
        );
        let old_font = SelectObject(dc, HGDIOBJ(font.0));
        SetTextColor(dc, color(255, 255, 255));
        SetBkMode(dc, TRANSPARENT);
        let mut utf16: Vec<u16> = text.encode_utf16().collect();
        let mut area = rect(0, 0, w, h);
        DrawTextW(dc, &mut utf16, &mut area, flags | DT_NOPREFIX);
        let _ = GdiFlush();
        let source = std::slice::from_raw_parts(bits.cast::<u8>(), (w * h * 4) as usize);
        let mut mask = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            for x in 0..width {
                let mut sum = 0u32;
                for sy in 0..SS {
                    for sx in 0..SS {
                        let i = (((y * SS + sy) * w + x * SS + sx) * 4) as usize;
                        sum += u32::from(source[i]);
                    }
                }
                mask.push(((sum + 2) / 4) as u8);
            }
        }
        SelectObject(dc, old_font);
        let _ = DeleteObject(HGDIOBJ(font.0));
        SelectObject(dc, old_bitmap);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(dc);
        Some(mask)
    }
}

unsafe fn label(
    bits: *mut u8,
    width: i32,
    height: i32,
    text: &str,
    area: RECT,
    size: i32,
    weight: i32,
    c: COLORREF,
    flags: DRAW_TEXT_FORMAT,
    dpi: u32,
) {
    unsafe {
        let w = area.right - area.left;
        let h = area.bottom - area.top;
        if w <= 0 || h <= 0 || bits.is_null() {
            return;
        }
        let key = (text.to_owned(), w, h, size, weight, flags.0, dpi);
        LABEL_MASKS.with(|cache| {
            let mut cache = cache.borrow_mut();
            if !cache.contains_key(&key) {
                if cache.len() >= 128 {
                    cache.clear();
                }
                let Some(mask) = label_mask(text, w, h, size, weight, flags, dpi) else {
                    return;
                };
                cache.insert(key.clone(), mask);
            }
            let mask = &cache[&key];
            let target = std::slice::from_raw_parts_mut(bits, (width * height * 4) as usize);
            let rgb = [(c.0 >> 16) as u8, (c.0 >> 8) as u8, c.0 as u8];
            for y in 0..h {
                let dy = area.top + y;
                if dy < 0 || dy >= height {
                    continue;
                }
                for x in 0..w {
                    let dx = area.left + x;
                    if dx < 0 || dx >= width {
                        continue;
                    }
                    let alpha = u32::from(mask[(y * w + x) as usize]);
                    if alpha == 0 {
                        continue;
                    }
                    let i = ((dy * width + dx) * 4) as usize;
                    for channel in 0..3 {
                        target[i + channel] = ((u32::from(target[i + channel]) * (255 - alpha)
                            + u32::from(rgb[channel]) * alpha
                            + 127)
                            / 255) as u8;
                    }
                }
            }
        });
    }
}

// Signed distance to a rounded rectangle. Coverage is used for smooth alpha edges.
fn distance(x: f32, y: f32, l: f32, t: f32, r: f32, b: f32, radius: f32) -> f32 {
    let qx = (x - (l + r) * 0.5).abs() - (r - l) * 0.5 + radius;
    let qy = (y - (t + b) * 0.5).abs() - (b - t) * 0.5 + radius;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius
}
fn stroke(x: f32, y: f32, ax: f32, ay: f32, bx: f32, by: f32, radius: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    (x - ax - t * dx).hypot(y - ay - t * dy) - radius
}
fn coverage(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}
fn glyph(x: f32, y: f32, status: &str, ticks: u32) -> f32 {
    let circle = |cx: f32, cy: f32, radius: f32| (x - cx).hypot(y - cy) - radius;
    match status {
        "Idle" => {
            let mic = distance(x, y, 20.0, 13.5, 26.0, 23.0, 3.0).abs() - 0.9;
            let cradle = if y >= 20.5 {
                ((x - 23.0).hypot(y - 20.5) - 6.0).abs() - 0.9
            } else {
                f32::INFINITY
            };
            mic.min(cradle)
                .min(stroke(x, y, 23.0, 26.5, 23.0, 29.0, 0.9))
                .min(stroke(x, y, 20.0, 29.0, 26.0, 29.0, 0.9))
        }
        "Thinking" => {
            let pulse = (ticks as f32 * 0.08).sin() * 0.8;
            let star = stroke(x, y, 23.0, 15.0 - pulse, 23.0, 27.0 + pulse, 1.0).min(stroke(
                x,
                y,
                17.0 - pulse,
                21.0,
                29.0 + pulse,
                21.0,
                1.0,
            ));
            star.min(circle(29.0, 15.0, 1.15))
        }
        "Working" | "Starting microphone" | "Loading model" => {
            let angle = (y - 21.0).atan2(x - 23.0);
            let phase = ticks as f32 * 0.07;
            let arc = if (angle - phase).rem_euclid(std::f32::consts::TAU) < 4.7 {
                ((x - 23.0).hypot(y - 21.0) - 6.0).abs() - 1.0
            } else {
                f32::INFINITY
            };
            if status == "Working" {
                arc.min(stroke(x, y, 21.0, 18.5, 25.0, 21.0, 0.9))
                    .min(stroke(x, y, 25.0, 21.0, 21.0, 23.5, 0.9))
            } else {
                arc.min(circle(23.0, 21.0, 1.3))
            }
        }
        "Paused" => stroke(x, y, 19.0, 17.0, 19.0, 25.0, 1.25)
            .min(stroke(x, y, 25.0, 17.0, 25.0, 25.0, 1.25)),
        "Console approval required" | "Awaiting approval" => {
            let ring = ((x - 23.0).hypot(y - 21.0) - 7.0).abs() - 0.9;
            ring.min(stroke(x, y, 23.0, 17.0, 23.0, 21.5, 1.0))
                .min(circle(23.0, 25.0, 1.0))
        }
        "Task failed" | "Microphone unavailable" | "Voice unavailable" => {
            stroke(x, y, 18.0, 16.0, 28.0, 26.0, 1.15)
                .min(stroke(x, y, 28.0, 16.0, 18.0, 26.0, 1.15))
        }
        _ => {
            let mut d = f32::INFINITY;
            for i in 0..3 {
                let wave = (ticks as f32 * 0.18 + i as f32 * 1.9).sin() * 2.8;
                let h = [7.0, 13.0, 9.0][i] + wave;
                let bx = 17.35 + i as f32 * 5.0;
                d = d.min(stroke(
                    x,
                    y,
                    bx,
                    21.0 - h * 0.5 + 1.35,
                    bx,
                    21.0 + h * 0.5 - 1.35,
                    1.35,
                ));
            }
            d
        }
    }
}
fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    std::array::from_fn(|i| {
        (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t.clamp(0.0, 1.0)).round() as u8
    })
}
/// Statuses that pop the island out of its resting dot.
fn is_active_status(status: &str) -> bool {
    matches!(
        status,
        "Listening"
            | "Thinking"
            | "Working"
            | "Paused"
            | "Task failed"
            | "Microphone unavailable"
            | "Voice unavailable"
            | "Console approval required"
            | "Awaiting approval"
    )
}
fn accent(status: &str) -> [u8; 3] {
    match status {
        "Thinking" | "Starting microphone" | "Loading model" => [139, 160, 255],
        "Working" => [85, 202, 255],
        "Paused" | "Console approval required" | "Awaiting approval" => [255, 189, 104],
        "Task failed" | "Microphone unavailable" | "Voice unavailable" => [255, 116, 132],
        _ => [104, 224, 180],
    }
}
fn pixel(p: &mut [u8], rgb: [u8; 3]) {
    p[0] = rgb[2];
    p[1] = rgb[1];
    p[2] = rgb[0];
    p[3] = 255;
}
fn paint_shape(pixels: &mut [u8], width: usize, height: usize, s: &Island) {
    let k = s.dpi as f32 / 96.0;
    let a = accent(&s.status);
    // Resting state: a small camera-style dot with an accent core.
    if height as f32 <= 30.0 * k {
        let cx = width as f32 * 0.5;
        let cy = height as f32 * 0.5;
        let r = width.min(height) as f32 * 0.5;
        for y in 0..height {
            for x in 0..width {
                let xx = x as f32 + 0.5;
                let yy = y as f32 + 0.5;
                let dist = (xx - cx).hypot(yy - cy);
                let mut c = mix([15, 17, 23], [38, 43, 56], (1.0 - yy / height as f32) * 0.8);
                c = mix(c, a, (1.0 - (dist / (r * 0.5)).min(1.0)) * 0.08);
                if dist > r - 1.6 * k {
                    let rim = ((dist - (r - 1.6 * k)) / (1.6 * k)).clamp(0.0, 1.0);
                    c = mix(c, [96, 104, 122], rim * 0.85);
                }
                c = mix(c, a, coverage(dist - 3.2 * k));
                let p = &mut pixels[(y * width + x) * 4..][..4];
                pixel(p, c);
            }
        }
        return;
    }
    let radius = (height as f32 * 0.5).min(27.0 * k);
    for y in 0..height {
        for x in 0..width {
            let xx = x as f32 + 0.5;
            let yy = y as f32 + 0.5;
            let d = distance(xx, yy, 0.0, 0.0, width as f32, height as f32, radius);
            let glow = (1.0 - ((xx - 23.0 * k).hypot(yy - 22.0 * k) / (70.0 * k))).clamp(0.0, 1.0);
            let mut c = mix([15, 17, 23], [35, 39, 51], (1.0 - yy / height as f32) * 0.7);
            c = mix(c, a, glow * 0.13);
            if d > -1.8 * k {
                c = mix(
                    c,
                    [81, 88, 107],
                    (1.0 - ((-d) / (1.8 * k)).clamp(0.0, 1.0)) * 0.65,
                );
            }
            // The status glyph is a rounded tile with animated waveform or state marks.
            let tile = distance(xx, yy, 10.0 * k, 8.0 * k, 36.0 * k, 34.0 * k, 9.0 * k);
            c = mix(c, mix([24, 29, 39], a, 0.19), coverage(tile));
            // Glyph distances are needed only in the small status tile.
            if xx >= 12.0 * k && xx <= 34.0 * k && yy >= 10.0 * k && yy <= 32.0 * k {
                let ux = xx / k;
                let uy = yy / k;
                let mark = glyph(ux, uy, &s.status, s.ticks);
                c = mix(c, a, coverage(mark * k));
            }
            if height as f32 > 100.0 * k {
                let line = distance(
                    xx,
                    yy,
                    16.0 * k,
                    48.0 * k,
                    width as f32 - 16.0 * k,
                    49.0 * k,
                    0.5 * k,
                );
                c = mix(c, [63, 68, 82], coverage(line) * 0.8);
                let button = distance(
                    xx,
                    yy,
                    16.0 * k,
                    108.0 * k,
                    width as f32 - 16.0 * k,
                    140.0 * k,
                    10.0 * k,
                );
                c = mix(c, [44, 49, 64], coverage(button));
                let close = distance(
                    xx,
                    yy,
                    width as f32 - 40.0 * k,
                    58.0 * k,
                    width as f32 - 16.0 * k,
                    82.0 * k,
                    8.0 * k,
                );
                c = mix(c, [39, 44, 56], coverage(close));
            }
            let p = &mut pixels[(y * width + x) * 4..][..4];
            pixel(p, c);
        }
    }
}
struct Frame {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}
impl Frame {
    fn pixels(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.bits, (self.width * self.height * 4) as usize) }
    }
}
impl Drop for Frame {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.dc);
        }
    }
}
unsafe fn render_frame(s: &Island) -> anyhow::Result<Frame> {
    unsafe {
        let width = scale(s.width, s.dpi).max(1);
        let height = scale(s.height, s.dpi).max(1);
        let dc = CreateCompatibleDC(None);
        anyhow::ensure!(!dc.0.is_null(), "CreateCompatibleDC failed");
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB.0;
        let mut bits = std::ptr::null_mut();
        let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(bitmap) => bitmap,
            Err(error) => {
                let _ = DeleteDC(dc);
                return Err(error.into());
            }
        };
        let old = SelectObject(dc, HGDIOBJ(bitmap.0));
        let frame = Frame {
            dc,
            bitmap,
            old,
            bits: bits.cast(),
            width,
            height,
        };
        let pixels = std::slice::from_raw_parts_mut(frame.bits, (width * height * 4) as usize);
        paint_shape(pixels, width as usize, height as usize, s);
        let r = |l, t, r, b| {
            rect(
                scale(l, s.dpi),
                scale(t, s.dpi),
                scale(r, s.dpi),
                scale(b, s.dpi),
            )
        };
        let single = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
        if s.height >= 38 {
            label(
                frame.bits,
                width,
                height,
                "DYNAMO",
                r(44, 0, 117, 44),
                13,
                600,
                color(242, 244, 250),
                single,
                s.dpi,
            );
            label(
                frame.bits,
                width,
                height,
                &s.status,
                r(119, 0, s.width - 31, 44),
                13,
                400,
                color(183, 193, 211),
                single,
                s.dpi,
            );
            label(
                frame.bits,
                width,
                height,
                if s.open { "⌃" } else { "⌄" },
                r(s.width - 29, 0, s.width - 8, 44),
                16,
                500,
                color(160, 171, 194),
                single | DT_CENTER,
                s.dpi,
            );
        }
        if s.height > 100 {
            label(
                frame.bits,
                width,
                height,
                "VOICE ASSISTANT",
                r(18, 52, 160, 73),
                11,
                600,
                color(147, 158, 180),
                single,
                s.dpi,
            );
            label(
                frame.bits,
                width,
                height,
                "×",
                r(s.width - 40, 58, s.width - 16, 82),
                18,
                400,
                color(201, 209, 223),
                single | DT_CENTER,
                s.dpi,
            );
            label(
                frame.bits,
                width,
                height,
                &s.status,
                r(18, 76, s.width - 48, 102),
                17,
                600,
                color(236, 240, 249),
                single,
                s.dpi,
            );
            let hint = match s.status.as_str() {
                "Thinking" | "Working" => "Task in progress",
                "Paused" => "Task paused",
                "Task failed" => "Say hey Dynamo to try again",
                "Microphone unavailable" => "Check your microphone connection",
                "Voice unavailable" => "Voice recognition could not start",
                "Console approval required" => "Continue this task in the console",
                "Awaiting approval" => "Review the Windows confirmation",
                "Listening" => "Say hey Dynamo, followed by your task",
                "Starting microphone" | "Loading model" => "Preparing local voice recognition",
                _ => "Say hey Dynamo, followed by your task",
            };
            label(
                frame.bits,
                width,
                height,
                hint,
                r(25, 108, s.width - 23, 140),
                13,
                500,
                color(203, 212, 231),
                single,
                s.dpi,
            );
        }
        if !s.transcript.is_empty() && s.status == "Listening" && s.height >= COMPACT_H + 14 {
            let line_top = s.height - TRANSCRIPT_H;
            label(
                frame.bits,
                width,
                height,
                &s.transcript,
                r(18, line_top + 1, s.width - 18, s.height - 3),
                12,
                500,
                color(200, 214, 245),
                single,
                s.dpi,
            );
        }
        let _ = GdiFlush();
        // Apply the silhouette after GDI text, which does not preserve alpha.
        let radius = (height as f32 * 0.5).min(scale(27, s.dpi) as f32);
        for y in 0..height as usize {
            for x in 0..width as usize {
                let d = distance(
                    x as f32 + 0.5,
                    y as f32 + 0.5,
                    0.0,
                    0.0,
                    width as f32,
                    height as f32,
                    radius,
                );
                let a = coverage(d);
                let p = &mut pixels[(y * width as usize + x) * 4..][..4];
                for v in &mut p[..3] {
                    *v = (*v as f32 * a).round() as u8;
                }
                p[3] = (a * 255.0).round() as u8;
            }
        }
        Ok(frame)
    }
}

unsafe fn present(hwnd: HWND) {
    unsafe {
        let s = ISLAND.with(|v| v.borrow().clone());
        let Ok(frame) = render_frame(&s) else {
            return;
        };
        let width = frame.width;
        let height = frame.height;
        let point = POINT {
            x: (GetSystemMetrics(SM_CXSCREEN) - width) / 2,
            y: scale(10, s.dpi),
        };
        let size = SIZE {
            cx: width,
            cy: height,
        };
        let origin = POINT::default();
        let blend = BLENDFUNCTION {
            BlendOp: 0,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: 1,
        };
        let _ = UpdateLayeredWindow(
            hwnd,
            None,
            Some(&point),
            Some(&size),
            Some(frame.dc),
            Some(&origin),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
    }
}

/// Render a preview using the same bitmap and text path as the live island.
pub(crate) fn export_frame(
    status: &str,
    output: &std::path::Path,
    expanded: bool,
) -> anyhow::Result<()> {
    // Match the live island: idle exports as the dot, active states as the pill.
    let (width, height) = if expanded {
        (OPEN_W, OPEN_H)
    } else if is_active_status(status) {
        (COMPACT_W, COMPACT_H)
    } else {
        (DOT_W, DOT_H)
    };
    let s = Island {
        open: expanded,
        idle_ticks: 0,
        width,
        height,
        ticks: 12,
        status: status.to_owned(),
        transcript: String::new(),
        dpi: 96,
    };
    let frame = unsafe { render_frame(&s)? };
    // A top-down 32-bit BMP, composited onto a neutral background.
    let image_size = (frame.width * frame.height * 4) as u32;
    let mut bytes = Vec::with_capacity(54 + image_size as usize);
    bytes.extend_from_slice(b"BM");
    bytes.extend_from_slice(&(54 + image_size).to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&54u32.to_le_bytes());
    bytes.extend_from_slice(&40u32.to_le_bytes());
    bytes.extend_from_slice(&frame.width.to_le_bytes());
    bytes.extend_from_slice(&(-frame.height).to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&32u16.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&image_size.to_le_bytes());
    bytes.extend_from_slice(&[0; 16]);
    for p in frame.pixels().chunks_exact(4) {
        // The renderer stores premultiplied BGRA.
        let inverse = 255u16 - p[3] as u16;
        for (channel, background) in p[..3].iter().zip([53u16, 45, 42]) {
            bytes.push((*channel as u16 + (background * inverse + 127) / 255).min(255) as u8);
        }
        bytes.push(255);
    }
    std::fs::write(output, bytes)?;
    Ok(())
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            SHOW_ISLAND => {
                ISLAND.with(|v| {
                    let mut s = v.borrow_mut();
                    s.open = true;
                    s.idle_ticks = 0;
                });
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let dpi = (wp.0 & 0xffff) as u32;
                if dpi > 0 {
                    ISLAND.with(|v| v.borrow_mut().dpi = dpi);
                    present(hwnd);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let x = (lp.0 & 0xffff) as i32;
                let y = ((lp.0 >> 16) & 0xffff) as i32;
                let (close, _console) = ISLAND.with(|v| {
                    let mut s = v.borrow_mut();
                    let x = x * 96 / s.dpi as i32;
                    let y = y * 96 / s.dpi as i32;
                    if s.open && y >= 54 && y <= 86 && x >= s.width - 46 {
                        (true, false)
                    } else if y < 48 {
                        s.open = !s.open;
                        s.idle_ticks = 0;
                        (false, false)
                    } else {
                        (false, false)
                    }
                });
                if close {
                    let _ = DestroyWindow(hwnd);
                }

                LRESULT(0)
            }
            WM_TIMER => {
                let (changed, refresh, pulse) = ISLAND.with(|v| {
                    let mut s = v.borrow_mut();
                    if s.idle_ticks > 0 {
                        s.idle_ticks -= 1;
                    }
                    // Idle rests as a small dot. Activity pops out a pill; a click opens the panel.
                    let active = is_active_status(&s.status) || s.idle_ticks > 0;
                    let has_transcript = !s.transcript.is_empty() && s.status == "Listening";
                    let (tw, th) = if s.open {
                        (
                            OPEN_W,
                            OPEN_H + if has_transcript { TRANSCRIPT_H } else { 0 },
                        )
                    } else if active {
                        if has_transcript {
                            (380, COMPACT_H + TRANSCRIPT_H)
                        } else {
                            (COMPACT_W, COMPACT_H)
                        }
                    } else {
                        (DOT_W, DOT_H)
                    };
                    let step = |n: i32, t: i32| {
                        let d = t - n;
                        if d.abs() <= 1 {
                            t
                        } else {
                            n + ((d as f32 * 0.23).round() as i32).abs().max(1) * d.signum()
                        }
                    };
                    let w = step(s.width, tw);
                    let h = step(s.height, th);
                    let changed = w != s.width || h != s.height;
                    s.width = w;
                    s.height = h;
                    s.ticks = s.ticks.wrapping_add(1);
                    (
                        changed,
                        s.ticks % 10 == 0,
                        s.ticks % 2 == 0
                            && matches!(
                                s.status.as_str(),
                                "Thinking"
                                    | "Working"
                                    | "Listening"
                                    | "Starting microphone"
                                    | "Loading model"
                            ),
                    )
                });
                let updated = {
                    let transcript = super::state::read_transcript();
                    let status_changed = if refresh {
                        let status = super::state::read_status();
                        ISLAND.with(|v| {
                            let mut s = v.borrow_mut();
                            if s.status != status {
                                let was_active = is_active_status(&s.status);
                                s.status = status;
                                if is_active_status(&s.status) {
                                    s.idle_ticks = 0;
                                } else if was_active && !s.open {
                                    // Linger briefly after activity, then collapse back to the dot.
                                    s.idle_ticks = 90;
                                } else if !s.open {
                                    s.idle_ticks = 0;
                                }
                                true
                            } else {
                                false
                            }
                        })
                    } else {
                        false
                    };
                    let transcript_changed = ISLAND.with(|v| {
                        let mut s = v.borrow_mut();
                        if s.transcript != transcript {
                            s.transcript = transcript;
                            true
                        } else {
                            false
                        }
                    });
                    status_changed || transcript_changed
                };
                if changed || pulse || updated {
                    present(hwnd);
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
struct DpiContextGuard(DPI_AWARENESS_CONTEXT);
impl Drop for DpiContextGuard {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            unsafe {
                SetThreadDpiAwarenessContext(self.0);
            }
        }
    }
}

/// Reveal the existing island before starting another voice listener.
pub(super) fn show_existing() -> bool {
    unsafe {
        let Ok(hwnd) = FindWindowW(w!("DynamoIslandWindow"), PCWSTR::null()) else {
            return false;
        };
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = PostMessageW(Some(hwnd), SHOW_ISLAND, WPARAM(0), LPARAM(0));
        true
    }
}

pub(crate) fn run() -> anyhow::Result<()> {
    unsafe {
        // Keep per-monitor DPI awareness local to the island's UI thread.
        let _dpi_guard = DpiContextGuard(SetThreadDpiAwarenessContext(
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        ));
        if FindWindowW(w!("DynamoIslandWindow"), PCWSTR::null()).is_ok() {
            return Ok(());
        }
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
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            w!("DynamoIslandWindow"),
            w!("Dynamo"),
            WS_POPUP,
            (GetSystemMetrics(SM_CXSCREEN) - DOT_W) / 2,
            10,
            DOT_W,
            DOT_H,
            None,
            None,
            Some(instance),
            None,
        )?;
        let dpi = GetDpiForWindow(hwnd).max(96);
        ISLAND.with(|v| {
            *v.borrow_mut() = Island {
                open: false,
                idle_ticks: 0,
                width: DOT_W,
                height: DOT_H,
                ticks: 0,
                status: super::state::read_status(),
                transcript: String::new(),
                dpi,
            }
        });
        present(hwnd);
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
