//! 把真实鼠标光标合成进采集帧。
//!
//! `xcap` 的 GDI 采集路径不绘制光标，WGC 路径又显式关闭了光标捕获，
//! 控制端因此完全看不到指针，看起来就像"鼠标失灵"。这里在每帧采集后
//! 把系统光标画进 RGBA 缓冲，原生客户端与 Web 控制端都能显示真实光标。

use image::RgbaImage;

/// Draws the current physical cursor into `pixels` at the monitor origin.
///
/// The host process is per-monitor DPI aware, xcap reports DEVMODE monitor
/// coordinates (physical pixels) and `GetCursorInfo` returns the cursor on
/// the same physical grid, so the overlay maps 1:1. Works for multi-monitor
/// layouts: the cursor is only drawn when its position falls on this frame.
#[cfg(target_os = "windows")]
pub(crate) fn overlay(pixels: &mut RgbaImage, origin_x: i32, origin_y: i32) {
    use std::ffi::c_void;

    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, GetObjectW,
        ReleaseDC, SelectObject, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        HBITMAP, HGDIOBJ,
    };
    use windows_sys::Win32::UI::HiDpi::{
        SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CopyIcon, DestroyIcon, DrawIconEx, GetCursorInfo, GetIconInfo, CURSORINFO, DI_NORMAL,
        ICONINFO,
    };

    /// Puts the calling thread on the physical pixel grid for the duration of
    /// one overlay. Capture workers are created long after the process-level
    /// DPI setup, so this guards against a thread inheriting a virtualized
    /// coordinate space where the cursor position would no longer match the
    /// DEVMODE monitor origins from xcap.
    struct DpiAwarenessGuard {
        previous: windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT,
    }
    impl Drop for DpiAwarenessGuard {
        fn drop(&mut self) {
            unsafe {
                SetThreadDpiAwarenessContext(self.previous);
            }
        }
    }
    let _guard = DpiAwarenessGuard {
        previous: unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
        },
    };

    let (frame_width, frame_height) = pixels.dimensions();
    if frame_width == 0 || frame_height == 0 {
        return;
    }
    let release_icon = |hbm_color: HBITMAP, hbm_mask: HBITMAP, icon| unsafe {
        if !hbm_color.is_null() {
            DeleteObject(hbm_color);
        }
        if !hbm_mask.is_null() {
            DeleteObject(hbm_mask);
        }
        DestroyIcon(icon);
    };

    unsafe {
        let mut info: CURSORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<CURSORINFO>() as u32;
        if GetCursorInfo(&mut info) == 0 || info.flags == 0 {
            return;
        }
        let icon = CopyIcon(info.hCursor);
        if icon.is_null() {
            return;
        }
        let mut icon_info: ICONINFO = std::mem::zeroed();
        if GetIconInfo(icon, &mut icon_info) == 0 {
            DestroyIcon(icon);
            return;
        }
        let mut bitmap: BITMAP = std::mem::zeroed();
        let color_size = GetObjectW(
            icon_info.hbmColor as HGDIOBJ,
            std::mem::size_of::<BITMAP>() as i32,
            &mut bitmap as *mut BITMAP as *mut c_void,
        );
        let (w, h) = if color_size != 0 {
            (bitmap.bmWidth, bitmap.bmHeight)
        } else if GetObjectW(
            icon_info.hbmMask as HGDIOBJ,
            std::mem::size_of::<BITMAP>() as i32,
            &mut bitmap as *mut BITMAP as *mut c_void,
        ) != 0
        {
            // 单色旧光标把 AND/XOR 两层掩码叠在同一张位图里，高是光标两倍。
            (bitmap.bmWidth, bitmap.bmHeight / 2)
        } else {
            release_icon(icon_info.hbmColor, icon_info.hbmMask, icon);
            return;
        };
        if w <= 0 || h <= 0 || w > 512 || h > 512 {
            release_icon(icon_info.hbmColor, icon_info.hbmMask, icon);
            return;
        }
        let screen_dc = GetDC(std::ptr::null_mut());
        if screen_dc.is_null() {
            release_icon(icon_info.hbmColor, icon_info.hbmMask, icon);
            return;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            release_icon(icon_info.hbmColor, icon_info.hbmMask, icon);
            return;
        }
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(
            mem_dc,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if dib.is_null() || bits.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            release_icon(icon_info.hbmColor, icon_info.hbmMask, icon);
            return;
        }
        let previous = SelectObject(mem_dc, dib as HGDIOBJ);
        let drawn = DrawIconEx(mem_dc, 0, 0, icon, w, h, 0, std::ptr::null_mut(), DI_NORMAL);
        GdiFlush();
        SelectObject(mem_dc, previous);
        let icon_x = info.ptScreenPos.x - origin_x - icon_info.xHotspot as i32;
        let icon_y = info.ptScreenPos.y - origin_y - icon_info.yHotspot as i32;
        if drawn != 0 {
            let buffer = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
            for row in 0..h {
                let dst_y = icon_y + row;
                if dst_y < 0 || dst_y >= frame_height as i32 {
                    continue;
                }
                for col in 0..w {
                    let dst_x = icon_x + col;
                    if dst_x < 0 || dst_x >= frame_width as i32 {
                        continue;
                    }
                    let offset = ((row * w + col) * 4) as usize;
                    let alpha = u32::from(buffer[offset + 3]);
                    if alpha == 0 {
                        continue;
                    }
                    // DrawIconEx 输出预乘 alpha 的 BGRA。
                    let pixel = pixels.get_pixel_mut(dst_x as u32, dst_y as u32);
                    let out = &mut pixel.0;
                    let dst_channels = [u32::from(out[0]), u32::from(out[1]), u32::from(out[2])];
                    let src = [
                        u32::from(buffer[offset + 2]),
                        u32::from(buffer[offset + 1]),
                        u32::from(buffer[offset]),
                    ];
                    for channel in 0..3 {
                        out[channel] =
                            (src[channel] + dst_channels[channel] * (255 - alpha) / 255) as u8;
                    }
                    out[3] = 255;
                }
            }
        }
        DeleteObject(dib as HGDIOBJ);
        DeleteDC(mem_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        release_icon(icon_info.hbmColor, icon_info.hbmMask, icon);
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn overlay(_pixels: &mut RgbaImage, _origin_x: i32, _origin_y: i32) {}
