use image::codecs::png::PngEncoder;
use image::{ColorType, ImageEncoder, RgbaImage};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenDesktopWindow {
    pub hwnd: isize,
    pub pid: u32,
    pub process_name: String,
    pub title: String,
    pub is_maximized: bool,
    pub is_topmost: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveOverride {
    pub hwnd: isize,
    pub pid: u32,
    pub topmost: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowCapture {
    pub file_name: String,
    pub path: String,
    pub title: String,
    pub data_url: String,
}

fn encode_base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = *chunk.get(1).unwrap_or(&0) as usize;
        let b2 = *chunk.get(2).unwrap_or(&0) as usize;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(triple >> 18) & 0x3F] as char);
        out.push(TABLE[(triple >> 12) & 0x3F] as char);
        out.push(if chunk.len() > 1 { TABLE[(triple >> 6) & 0x3F] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[triple & 0x3F] as char } else { '=' });
    }
    out
}

pub fn build_thumbnail_data_url(img: &RgbaImage) -> Result<String, String> {
    let max_w = 420u32;
    let thumb = if img.width() > max_w {
        let ratio = max_w as f32 / img.width() as f32;
        let h = ((img.height() as f32) * ratio).round().max(1.0) as u32;
        image::imageops::resize(img, max_w, h, image::imageops::FilterType::Triangle)
    } else {
        img.clone()
    };
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(thumb.as_raw(), thumb.width(), thumb.height(), ColorType::Rgba8.into())
        .map_err(|e| format!("PNG thumb encode failed: {e}"))?;
    Ok(format!("data:image/png;base64,{}", encode_base64(&bytes)))
}

pub fn load_overrides(path: &Path) -> Vec<ActiveOverride> {
    let Ok(txt) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&txt).unwrap_or_default()
}

pub fn save_overrides(path: &Path, items: &[ActiveOverride]) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if items.is_empty() {
        let _ = std::fs::remove_file(path);
    } else if let Ok(json) = serde_json::to_string_pretty(items) {
        let _ = std::fs::write(path, json);
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::c_void;
    use std::time::{SystemTime, UNIX_EPOCH};
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
    };
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, GetMonitorInfoW,
        MonitorFromWindow, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetAncestor, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
        GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
        IsWindowVisible, IsZoomed, SetForegroundWindow, SetWindowPos, ShowWindow, GA_ROOT,
        GWL_EXSTYLE, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SW_RESTORE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };

    #[inline]
    fn to_hwnd(raw: isize) -> HWND {
        HWND(raw as *mut c_void)
    }

    pub fn is_valid_window(raw: isize) -> bool {
        raw != 0 && unsafe { IsWindow(to_hwnd(raw)).as_bool() }
    }

    fn get_title(hwnd: HWND) -> String {
        unsafe {
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return String::new();
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let n = GetWindowTextW(hwnd, &mut buf);
            String::from_utf16_lossy(&buf[..n as usize])
        }
    }

    pub fn get_process_info(raw: isize) -> (u32, String) {
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(to_hwnd(raw), Some(&mut pid));
            if pid == 0 {
                return (0, "unknown".into());
            }
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return (pid, "system".into());
            };
            let mut buf = vec![0u16; 512];
            let mut len = buf.len() as u32;
            let name = if QueryFullProcessImageNameW(
                h,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok()
            {
                let full = String::from_utf16_lossy(&buf[..len as usize]);
                Path::new(&full)
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or(full)
            } else {
                "unknown".into()
            };
            let _ = windows::Win32::Foundation::CloseHandle(h);
            (pid, name)
        }
    }

    fn is_cloaked(hwnd: HWND) -> bool {
        unsafe {
            let mut cloaked: u32 = 0;
            let hr = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast::<c_void>(),
                std::mem::size_of::<u32>() as u32,
            );
            hr.is_ok() && cloaked != 0
        }
    }

    pub fn list_desktop_windows(exclude_pid: u32) -> Vec<OpenDesktopWindow> {
        struct Ctx {
            exclude_pid: u32,
            out: Vec<OpenDesktopWindow>,
        }
        unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam.0 as *mut Ctx);
            if !IsWindowVisible(hwnd).as_bool() || is_cloaked(hwnd) {
                return BOOL(1);
            }
            let root = GetAncestor(hwnd, GA_ROOT);
            if root != hwnd {
                return BOOL(1);
            }
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            if (ex & WS_EX_TOOLWINDOW.0) != 0 {
                return BOOL(1);
            }
            let title = get_title(hwnd);
            if title.trim().is_empty() {
                return BOOL(1);
            }
            let (pid, pname) = get_process_info(hwnd.0 as isize);
            if pid == 0 || pid == ctx.exclude_pid {
                return BOOL(1);
            }
            ctx.out.push(OpenDesktopWindow {
                hwnd: hwnd.0 as isize,
                pid,
                process_name: pname,
                title,
                is_maximized: IsZoomed(hwnd).as_bool(),
                is_topmost: (ex & WS_EX_TOPMOST.0) != 0,
            });
            BOOL(1)
        }

        let mut ctx = Ctx {
            exclude_pid,
            out: Vec::new(),
        };
        unsafe {
            let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut Ctx as isize));
        }
        ctx.out
    }

    pub fn get_foreground_window(exclude_pid: u32) -> Option<OpenDesktopWindow> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() || !IsWindow(hwnd).as_bool() {
                return None;
            }
            let (pid, pname) = get_process_info(hwnd.0 as isize);
            if pid == 0 || pid == exclude_pid {
                return None;
            }
            let title = get_title(hwnd);
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            Some(OpenDesktopWindow {
                hwnd: hwnd.0 as isize,
                pid,
                process_name: pname,
                title,
                is_maximized: IsZoomed(hwnd).as_bool(),
                is_topmost: (ex & WS_EX_TOPMOST.0) != 0,
            })
        }
    }

    pub fn pin_window(hwnd_raw: isize, topmost: bool) -> Result<(), String> {
        if !is_valid_window(hwnd_raw) {
            return Err("Window no longer exists".into());
        }
        unsafe {
            let hwnd = to_hwnd(hwnd_raw);
            if IsIconic(hwnd).as_bool() || (topmost && IsZoomed(hwnd).as_bool()) {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let insert_after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
            let _ = SetWindowPos(
                hwnd,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            if topmost {
                let _ = SetForegroundWindow(hwnd);
            }
        }
        Ok(())
    }

    pub fn snap_window(hwnd_raw: isize, preset: &str) -> Result<(), String> {
        if !is_valid_window(hwnd_raw) {
            return Err("Window no longer exists".into());
        }
        unsafe {
            let hwnd = to_hwnd(hwnd_raw);
            if IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
                return Err("Could not read monitor work area".into());
            }
            let wa = mi.rcWork;
            let w = (wa.right - wa.left).max(400);
            let h = (wa.bottom - wa.top).max(300);
            let (x, y, ww, hh) = match preset {
                "left" => (wa.left, wa.top, w / 2, h),
                "right" => (wa.left + w / 2, wa.top, w - w / 2, h),
                "top-right" => (wa.left + w / 2, wa.top, w - w / 2, h / 2),
                _ => (wa.left + w / 6, wa.top + h / 10, (w * 2) / 3, (h * 4) / 5),
            };
            let _ = SetWindowPos(hwnd, HWND::default(), x, y, ww, hh, SWP_NOACTIVATE);
        }
        Ok(())
    }

    pub fn capture_window_png(
        hwnd_raw: isize,
        window_title: &str,
        captures_dir: &Path,
    ) -> Result<WindowCapture, String> {
        if !is_valid_window(hwnd_raw) {
            return Err("Target window no longer exists".into());
        }
        unsafe {
            let hwnd = to_hwnd(hwnd_raw);
            if IsIconic(hwnd).as_bool() {
                return Err("Target window is minimized — restore it first".into());
            }
            let mut wr = RECT::default();
            GetWindowRect(hwnd, &mut wr).map_err(|e| format!("GetWindowRect failed: {e}"))?;
            let w = wr.right - wr.left;
            let h = wr.bottom - wr.top;
            if w <= 0 || h <= 0 {
                return Err("Target window has zero bounds".into());
            }
            let mut ext = wr;
            let _ = DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut ext as *mut RECT).cast::<c_void>(),
                std::mem::size_of::<RECT>() as u32,
            );

            let hdc_win = GetDC(hwnd);
            if hdc_win.0.is_null() {
                return Err("GetDC failed".into());
            }
            let hdc_mem = CreateCompatibleDC(hdc_win);
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let hbm = CreateDIBSection(hdc_mem, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| format!("CreateDIBSection failed: {e}"))?;
            let old = SelectObject(hdc_mem, hbm);
            let printed = PrintWindow(hwnd, hdc_mem, PRINT_WINDOW_FLAGS(2)).as_bool();
            if !printed {
                let _ = PrintWindow(hwnd, hdc_mem, PRINT_WINDOW_FLAGS(0));
            }
            let bgra = if !bits.is_null() {
                std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec()
            } else {
                Vec::new()
            };
            SelectObject(hdc_mem, old);
            let _ = DeleteObject(hbm);
            let _ = DeleteDC(hdc_mem);
            ReleaseDC(hwnd, hdc_win);

            if bgra.is_empty() {
                return Err("Window surface buffer was empty".into());
            }
            let mut rgba = Vec::with_capacity(bgra.len());
            for px in bgra.chunks_exact(4) {
                rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
            }
            let full = RgbaImage::from_raw(w as u32, h as u32, rgba)
                .ok_or_else(|| "Failed to build image".to_string())?;

            let cx = (ext.left - wr.left).max(0) as u32;
            let cy = (ext.top - wr.top).max(0) as u32;
            let cw = ((ext.right - ext.left).max(1) as u32).min(full.width().saturating_sub(cx));
            let ch = ((ext.bottom - ext.top).max(1) as u32).min(full.height().saturating_sub(cy));
            let cropped = if cw > 10 && ch > 10 {
                image::imageops::crop_imm(&full, cx, cy, cw, ch).to_image()
            } else {
                full
            };

            std::fs::create_dir_all(captures_dir).map_err(|e| e.to_string())?;
            let slug: String = window_title
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .take(28)
                .collect();
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let fname = format!("{}_{}.png", slug.trim_matches('_'), ts);
            let out_path = captures_dir.join(&fname);
            cropped
                .save(&out_path)
                .map_err(|e| format!("Save PNG failed: {e}"))?;
            let data_url = build_thumbnail_data_url(&cropped)?;

            Ok(WindowCapture {
                file_name: fname,
                path: out_path.to_string_lossy().to_string(),
                title: window_title.to_string(),
                data_url,
            })
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn is_valid_window(_raw: isize) -> bool { false }
    pub fn get_process_info(_raw: isize) -> (u32, String) { (0, "unknown".into()) }
    pub fn list_desktop_windows(_exclude_pid: u32) -> Vec<OpenDesktopWindow> { Vec::new() }
    pub fn get_foreground_window(_exclude_pid: u32) -> Option<OpenDesktopWindow> { None }
    pub fn pin_window(_hwnd_raw: isize, _topmost: bool) -> Result<(), String> { Err("Windows only".into()) }
    pub fn snap_window(_hwnd_raw: isize, _preset: &str) -> Result<(), String> { Err("Windows only".into()) }
    pub fn capture_window_png(_hwnd_raw: isize, _title: &str, _dir: &Path) -> Result<WindowCapture, String> { Err("Windows only".into()) }
}

pub use imp::{capture_window_png, get_foreground_window, get_process_info, is_valid_window, list_desktop_windows, pin_window, snap_window};

pub fn recover_crashed_overrides(path: &Path) -> usize {
    let items = load_overrides(path);
    let mut recovered = 0usize;
    for ov in items {
        if is_valid_window(ov.hwnd) {
            let (live_pid, _) = get_process_info(ov.hwnd);
            if live_pid != 0 && live_pid == ov.pid && ov.topmost {
                let _ = pin_window(ov.hwnd, false);
                recovered += 1;
            }
        }
    }
    let _ = std::fs::remove_file(path);
    recovered
}

pub fn restore_all_overrides(path: &Path) -> usize {
    recover_crashed_overrides(path)
}
