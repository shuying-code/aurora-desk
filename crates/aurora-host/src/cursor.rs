//! Real system cursor support for captured frames.
//!
//! Modern controllers composite the cursor themselves: the host only samples
//! position/visibility every frame (one cheap `GetCursorInfo` call) and
//! renders the glyph to PNG once per shape change. Legacy controllers
//! (browsers, older clients) keep the old path: the cursor is burned into
//! each frame via [`overlay`].

use image::RgbaImage;

/// Shape geometry keyed by the current cursor handle, so `GetIconInfo` only
/// runs when the handle actually changes instead of on every capture.
#[derive(Default)]
pub(crate) struct CursorGeometryCache {
    handle: isize,
    width: u16,
    height: u16,
    hotspot_x: u16,
    hotspot_y: u16,
}

/// One cheap per-capture cursor observation in monitor-local coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CursorSample {
    pub(crate) visible: bool,
    /// Hotspot position in monitor-local physical pixels (`pt - origin`).
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) handle: isize,
    pub(crate) width: u16,
    pub(crate) height: u16,
    pub(crate) hotspot_x: u16,
    pub(crate) hotspot_y: u16,
}

impl CursorSample {
    pub(crate) fn hash(&self) -> u64 {
        cursor_hash(
            self.handle,
            self.width,
            self.height,
            self.hotspot_x,
            self.hotspot_y,
        )
    }
}

/// A rendered cursor glyph ready to ship to a controller.
#[derive(Debug, Clone)]
pub(crate) struct CursorShapeData {
    pub(crate) hash: u64,
    pub(crate) width: u16,
    pub(crate) height: u16,
    pub(crate) hotspot_x: u16,
    pub(crate) hotspot_y: u16,
    /// RGBA PNG with straight (non-premultiplied) alpha.
    pub(crate) png: Vec<u8>,
}

pub(crate) fn cursor_hash(
    handle: isize,
    width: u16,
    height: u16,
    hotspot_x: u16,
    hotspot_y: u16,
) -> u64 {
    // FNV-1a over the shape-defining tuple; a collision only wastes a rare
    // re-render, it cannot corrupt state.
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for chunk in [
        handle as u64,
        u64::from(width),
        u64::from(height),
        u64::from(hotspot_x),
        u64::from(hotspot_y),
    ] {
        for byte in chunk.to_le_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

/// Samples the physical cursor once. Cheap: position plus cached geometry,
/// no glyph rendering on this path.
#[cfg(target_os = "windows")]
pub(crate) fn sample(
    origin_x: i32,
    origin_y: i32,
    cache: &mut CursorGeometryCache,
) -> Option<CursorSample> {
    use std::ffi::c_void;

    use windows_sys::Win32::Graphics::Gdi::{GetObjectW, BITMAP, HGDIOBJ};
    use windows_sys::Win32::UI::HiDpi::{
        SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CopyIcon, DestroyIcon, GetCursorInfo, GetIconInfo, CURSORINFO, ICONINFO,
    };

    struct DpiGuard {
        previous: windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT,
    }
    impl Drop for DpiGuard {
        fn drop(&mut self) {
            unsafe {
                SetThreadDpiAwarenessContext(self.previous);
            }
        }
    }
    let _guard = DpiGuard {
        previous: unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
        },
    };

    unsafe {
        let mut info: CURSORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<CURSORINFO>() as u32;
        if GetCursorInfo(&mut info) == 0 {
            return None;
        }
        let handle = info.hCursor as isize;
        if handle == 0 {
            return None;
        }
        if cache.handle != handle {
            let icon = CopyIcon(info.hCursor);
            if icon.is_null() {
                return None;
            }
            let mut icon_info: ICONINFO = std::mem::zeroed();
            let ok = GetIconInfo(icon, &mut icon_info) != 0;
            let mut bitmap: BITMAP = std::mem::zeroed();
            let color_size = GetObjectW(
                icon_info.hbmColor as HGDIOBJ,
                std::mem::size_of::<BITMAP>() as i32,
                &mut bitmap as *mut BITMAP as *mut c_void,
            );
            let (width, height) = if color_size != 0 {
                (bitmap.bmWidth, bitmap.bmHeight)
            } else if ok
                && GetObjectW(
                    icon_info.hbmMask as HGDIOBJ,
                    std::mem::size_of::<BITMAP>() as i32,
                    &mut bitmap as *mut BITMAP as *mut c_void,
                ) != 0
            {
                // 单色旧光标把 AND/XOR 两层掩码叠在同一张位图里，高是光标两倍。
                (bitmap.bmWidth, bitmap.bmHeight / 2)
            } else {
                (0, 0)
            };
            if ok && width > 0 && height > 0 && width <= 512 && height <= 512 {
                cache.handle = handle;
                cache.width = width as u16;
                cache.height = height as u16;
                cache.hotspot_x = icon_info.xHotspot.clamp(0, 512) as u16;
                cache.hotspot_y = icon_info.yHotspot.clamp(0, 512) as u16;
            }
            if !icon_info.hbmColor.is_null() {
                windows_sys::Win32::Graphics::Gdi::DeleteObject(icon_info.hbmColor);
            }
            if !icon_info.hbmMask.is_null() {
                windows_sys::Win32::Graphics::Gdi::DeleteObject(icon_info.hbmMask);
            }
            DestroyIcon(icon);
            if cache.handle != handle {
                return None;
            }
        }
        Some(CursorSample {
            visible: info.flags != 0,
            x: info.ptScreenPos.x - origin_x,
            y: info.ptScreenPos.y - origin_y,
            handle,
            width: cache.width,
            height: cache.height,
            hotspot_x: cache.hotspot_x,
            hotspot_y: cache.hotspot_y,
        })
    }
}

/// Renders the current glyph to a PNG once. Called only when the shape hash
/// changed, so its GDI cost is amortized over the whole session.
#[cfg(target_os = "windows")]
pub(crate) fn render(sample: &CursorSample) -> Option<CursorShapeData> {
    use std::ffi::c_void;

    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
    };
    use windows_sys::Win32::UI::HiDpi::{
        SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CopyIcon, DestroyIcon, DrawIconEx, DI_NORMAL,
    };

    struct DpiGuard {
        previous: windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT,
    }
    impl Drop for DpiGuard {
        fn drop(&mut self) {
            unsafe {
                SetThreadDpiAwarenessContext(self.previous);
            }
        }
    }
    let _guard = DpiGuard {
        previous: unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
        },
    };

    let (width, height) = (u32::from(sample.width), u32::from(sample.height));
    if width == 0 || height == 0 {
        return None;
    }
    unsafe {
        let screen_dc = GetDC(std::ptr::null_mut());
        if screen_dc.is_null() {
            return None;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return None;
        }
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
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
            return None;
        }
        let previous = SelectObject(mem_dc, dib as HGDIOBJ);
        let icon = CopyIcon(sample.handle as windows_sys::Win32::UI::WindowsAndMessaging::HICON);
        let drawn = DrawIconEx(
            mem_dc,
            0,
            0,
            icon,
            width as i32,
            height as i32,
            0,
            std::ptr::null_mut(),
            DI_NORMAL,
        );
        GdiFlush();
        SelectObject(mem_dc, previous);
        let mut encoded = None;
        if drawn != 0 {
            let buffer =
                std::slice::from_raw_parts(bits as *const u8, (width * height * 4) as usize);
            encoded = encode_cursor_png(buffer, width, height);
        }
        if !icon.is_null() {
            DestroyIcon(icon);
        }
        DeleteObject(dib as HGDIOBJ);
        DeleteDC(mem_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        encoded.map(|png| CursorShapeData {
            hash: sample.hash(),
            width: sample.width,
            height: sample.height,
            hotspot_x: sample.hotspot_x,
            hotspot_y: sample.hotspot_y,
            png,
        })
    }
}

#[cfg(target_os = "windows")]
fn encode_cursor_png(premultiplied_bgra: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    use image::codecs::png::PngEncoder;
    use image::{ColorType, ImageEncoder};

    // DrawIconEx 输出预乘 alpha 的 BGRA；PNG 需要非预乘 RGBA。
    let unpremultiply = |channel: u8, alpha: u32| -> u8 {
        if alpha == 0 {
            0
        } else if alpha == 255 {
            channel
        } else {
            (u32::from(channel) * 255 / alpha).min(255) as u8
        }
    };
    let mut straight = Vec::with_capacity(premultiplied_bgra.len());
    for pixel in premultiplied_bgra.chunks_exact(4) {
        let alpha = u32::from(pixel[3]);
        straight.push(unpremultiply(pixel[2], alpha));
        straight.push(unpremultiply(pixel[1], alpha));
        straight.push(unpremultiply(pixel[0], alpha));
        straight.push(pixel[3]);
    }
    let mut buffer = Vec::new();
    PngEncoder::new(&mut buffer)
        .write_image(&straight, width, height, ColorType::Rgba8.into())
        .ok()?;
    Some(buffer)
}

/// Draws the current physical cursor into `pixels` at the monitor origin.
///
/// Used only for controllers without cursor metadata support (browsers and
/// protocol peers predating the cursor channel).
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
pub(crate) fn sample(
    _origin_x: i32,
    _origin_y: i32,
    _cache: &mut CursorGeometryCache,
) -> Option<CursorSample> {
    None
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn render(_sample: &CursorSample) -> Option<CursorShapeData> {
    None
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn overlay(_pixels: &mut RgbaImage, _origin_x: i32, _origin_y: i32) {}
