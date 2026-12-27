//! 客户端本地原生光标渲染器（对应 Java 工程中的 `infrastructure.cursor` 层）。
//!
//! 操作系统级硬件光标形状同步，用于实现零延迟远程控制。
//! 在 Windows 上，合成器会以本地显示器刷新率在硬件光标平面直接渲染当前 `HCURSOR`，
//! 无任何网络往返延迟。本模块通过 `CreateIconIndirect` 将被控端直通 alpha 的 RGBA 光标图元
//! 转换为 32 位 `HCURSOR`，并子类化客户端 HWND 的 `WM_SETCURSOR` 消息处理，
//! 在指针悬停于远程画面上时保持该光标，并在离开画面或会话结束时立即恢复标准窗口光标。

/// 计算按显示画布比例缩放后的客户端光标精灵目标尺寸与热点。
///
/// 当缩放比处于 1:1 的 ±10% 范围内且源尺寸不超过 128×128 时，
/// 保留原始尺寸以避免不必要的重采样模糊。
#[allow(dead_code)]
pub(crate) fn target_cursor_dimensions(
    orig_w: u16,
    orig_h: u16,
    hotspot_x: u16,
    hotspot_y: u16,
    scale_x: f32,
    scale_y: f32,
) -> (u16, u16, u16, u16) {
    if orig_w == 0 || orig_h == 0 {
        return (1, 1, 0, 0);
    }
    let sx = if scale_x.is_finite() && scale_x > 0.0 {
        scale_x
    } else {
        1.0
    };
    let sy = if scale_y.is_finite() && scale_y > 0.0 {
        scale_y
    } else {
        1.0
    };
    let raw_w = f32::from(orig_w) * sx;
    let raw_h = f32::from(orig_h) * sy;
    let near_1x = (0.9..=1.1).contains(&(raw_w / f32::from(orig_w)))
        && (0.9..=1.1).contains(&(raw_h / f32::from(orig_h)));
    if near_1x && orig_w <= 128 && orig_h <= 128 {
        return (
            orig_w,
            orig_h,
            hotspot_x.min(orig_w.saturating_sub(1)),
            hotspot_y.min(orig_h.saturating_sub(1)),
        );
    }

    let min_long = f32::from(orig_w.max(orig_h).min(24).max(16));
    let max_long = 128.0_f32;
    let raw_long = raw_w.max(raw_h).max(1.0);
    let clamp_factor = if raw_long < min_long {
        min_long / raw_long
    } else if raw_long > max_long {
        max_long / raw_long
    } else {
        1.0
    };
    let target_w = (raw_w * clamp_factor).round().clamp(1.0, 128.0) as u16;
    let target_h = (raw_h * clamp_factor).round().clamp(1.0, 128.0) as u16;
    let target_hx = (f32::from(hotspot_x) * (f32::from(target_w) / f32::from(orig_w)))
        .round()
        .clamp(0.0, f32::from(target_w.saturating_sub(1))) as u16;
    let target_hy = (f32::from(hotspot_y) * (f32::from(target_h) / f32::from(orig_h)))
        .round()
        .clamp(0.0, f32::from(target_h.saturating_sub(1))) as u16;
    (target_w, target_h, target_hx, target_hy)
}

/// 当至少存在一个 RGBA 像素的 alpha 通道非零时返回 `true`。
///
/// Windows 会将 alpha 字节全为零的 32 位光标 DIB 视为旧版单色掩码光标，导致不可见或渲染损坏。
#[allow(dead_code)]
pub(crate) fn has_visible_alpha(rgba: &[u8]) -> bool {
    rgba.chunks_exact(4).any(|px| px[3] != 0)
}

#[cfg(windows)]
mod imp {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::sync::{
        atomic::{AtomicIsize, Ordering},
        Arc, Mutex, OnceLock,
    };

    use image::{imageops::FilterType, RgbaImage};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, GetDC, ReleaseDC, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, CreateIconIndirect, DestroyIcon, PostMessageW, SetCursor,
        GWLP_WNDPROC, HCURSOR, HICON, HTCLIENT, ICONINFO, WM_NCDESTROY, WM_SETCURSOR, WNDPROC,
    };

    #[cfg(target_pointer_width = "64")]
    use windows_sys::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW as set_window_long_ptr;
    #[cfg(target_pointer_width = "32")]
    use windows_sys::Win32::UI::WindowsAndMessaging::SetWindowLongW as set_window_long_ptr;

    const MAX_CACHED_CURSORS: usize = 64;

    struct HookEntry {
        orig_wndproc: isize,
        active_hcursor: Arc<AtomicIsize>,
    }

    static HOOKS: OnceLock<Mutex<HashMap<isize, HookEntry>>> = OnceLock::new();

    fn hooks() -> &'static Mutex<HashMap<isize, HookEntry>> {
        HOOKS.get_or_init(|| Mutex::new(HashMap::new()))
    }

    struct HcursorHandle(isize);

    impl Drop for HcursorHandle {
        fn drop(&mut self) {
            if self.0 != 0 {
                unsafe {
                    DestroyIcon(self.0 as HICON);
                }
            }
        }
    }

    #[cfg(target_pointer_width = "64")]
    unsafe fn set_wndproc(hwnd: HWND, proc: isize) -> isize {
        set_window_long_ptr(hwnd, GWLP_WNDPROC, proc)
    }

    #[cfg(target_pointer_width = "32")]
    unsafe fn set_wndproc(hwnd: HWND, proc: isize) -> isize {
        set_window_long_ptr(hwnd, GWLP_WNDPROC, proc as i32) as isize
    }

    unsafe extern "system" fn cursor_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let key = hwnd as isize;
        if msg == WM_SETCURSOR && (lparam as u32 & 0xFFFF) == HTCLIENT {
            let active = hooks()
                .lock()
                .ok()
                .and_then(|map| map.get(&key).map(|entry| entry.active_hcursor.clone()));
            if let Some(active) = active {
                let hcursor = active.load(Ordering::Acquire);
                if hcursor != 0 {
                    SetCursor(hcursor as HCURSOR);
                    return 1;
                }
            }
        }

        let orig = if msg == WM_NCDESTROY {
            let removed = hooks().lock().ok().and_then(|mut map| map.remove(&key));
            if let Some(entry) = removed {
                if entry.orig_wndproc != 0 {
                    set_wndproc(hwnd, entry.orig_wndproc);
                }
                entry.orig_wndproc
            } else {
                0
            }
        } else {
            hooks()
                .lock()
                .ok()
                .and_then(|map| map.get(&key).map(|entry| entry.orig_wndproc))
                .unwrap_or(0)
        };

        let wndproc: WNDPROC = if orig != 0 {
            Some(std::mem::transmute::<
                isize,
                unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
            >(orig))
        } else {
            None
        };
        CallWindowProcW(wndproc, hwnd, msg, wparam, lparam)
    }

    fn create_hcursor_from_rgba(
        rgba: &[u8],
        orig_w: u16,
        orig_h: u16,
        target_w: u16,
        target_h: u16,
        target_hx: u16,
        target_hy: u16,
    ) -> Option<HcursorHandle> {
        if orig_w == 0 || orig_h == 0 || target_w == 0 || target_h == 0 {
            return None;
        }
        let expected_len = usize::from(orig_w)
            .checked_mul(usize::from(orig_h))?
            .checked_mul(4)?;
        if rgba.len() != expected_len || !super::has_visible_alpha(rgba) {
            return None;
        }

        let resized_buf;
        let pixels: &[u8] = if (target_w, target_h) != (orig_w, orig_h) {
            let image = RgbaImage::from_raw(u32::from(orig_w), u32::from(orig_h), rgba.to_vec())?;
            let resized = image::imageops::resize(
                &image,
                u32::from(target_w),
                u32::from(target_h),
                FilterType::Triangle,
            );
            resized_buf = resized.into_raw();
            if !super::has_visible_alpha(&resized_buf) {
                return None;
            }
            &resized_buf
        } else {
            rgba
        };

        let w = i32::from(target_w);
        let h = i32::from(target_h);
        unsafe {
            let screen_dc = GetDC(std::ptr::null_mut());
            if screen_dc.is_null() {
                return None;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // 自顶向下 DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                },
                ..std::mem::zeroed()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let hbm_color: HBITMAP = CreateDIBSection(
                screen_dc,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            );
            if hbm_color.is_null() || bits.is_null() {
                if !hbm_color.is_null() {
                    DeleteObject(hbm_color as HGDIOBJ);
                }
                ReleaseDC(std::ptr::null_mut(), screen_dc);
                return None;
            }

            // 将直通 RGBA 复制为直通 BGRA（Windows 要求非预乘 BGRA）。
            let dst = std::slice::from_raw_parts_mut(bits as *mut u8, pixels.len());
            for (src_px, dst_px) in pixels.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
                dst_px[0] = src_px[2];
                dst_px[1] = src_px[1];
                dst_px[2] = src_px[0];
                dst_px[3] = src_px[3];
            }

            // CreateIconIndirect 所需的按 WORD 对齐的全零 1-bpp 单色掩码。
            let mask_stride = ((usize::from(target_w) + 15) / 16) * 2;
            let mask_bits = vec![0u8; mask_stride * usize::from(target_h)];
            let hbm_mask: HBITMAP = CreateBitmap(w, h, 1, 1, mask_bits.as_ptr().cast());
            let mut result = None;
            if !hbm_mask.is_null() {
                let icon_info = ICONINFO {
                    fIcon: 0, // 光标而非图标
                    xHotspot: u32::from(target_hx),
                    yHotspot: u32::from(target_hy),
                    hbmMask: hbm_mask,
                    hbmColor: hbm_color,
                };
                let handle = CreateIconIndirect(&icon_info);
                if !handle.is_null() {
                    result = Some(HcursorHandle(handle as isize));
                }
                DeleteObject(hbm_mask as HGDIOBJ);
            }
            DeleteObject(hbm_color as HGDIOBJ);
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            result
        }
    }

    pub(crate) struct NativeCursorManager {
        hwnd: Option<isize>,
        active: Option<Arc<AtomicIsize>>,
        cache: HashMap<(u64, u16, u16), HcursorHandle>,
    }

    impl Default for NativeCursorManager {
        fn default() -> Self {
            Self {
                hwnd: None,
                active: None,
                cache: HashMap::new(),
            }
        }
    }

    impl NativeCursorManager {
        pub(crate) fn attach(&mut self, hwnd: isize) {
            if hwnd == 0 || self.hwnd == Some(hwnd) {
                return;
            }
            self.detach();
            let active = Arc::new(AtomicIsize::new(0));
            let mut map = match hooks().lock() {
                Ok(map) => map,
                Err(_) => return,
            };
            if let Some(existing) = map.get(&hwnd) {
                self.hwnd = Some(hwnd);
                self.active = Some(existing.active_hcursor.clone());
                return;
            }
            let proc_addr = cursor_wndproc as *const () as isize;
            let orig = unsafe { set_wndproc(hwnd as HWND, proc_addr) };
            if orig == 0 {
                return;
            }
            map.insert(
                hwnd,
                HookEntry {
                    orig_wndproc: orig,
                    active_hcursor: active.clone(),
                },
            );
            self.hwnd = Some(hwnd);
            self.active = Some(active);
        }

        fn detach(&mut self) {
            self.clear_active();
            self.cache.clear();
            let Some(hwnd) = self.hwnd.take() else {
                self.active = None;
                return;
            };
            self.active = None;
            if let Ok(mut map) = hooks().lock() {
                if let Some(entry) = map.remove(&hwnd) {
                    if entry.orig_wndproc != 0 {
                        unsafe {
                            set_wndproc(hwnd as HWND, entry.orig_wndproc);
                        }
                    }
                }
            }
        }

        pub(crate) fn is_supported(&self) -> bool {
            self.hwnd.is_some() && self.active.is_some()
        }

        #[allow(clippy::too_many_arguments)]
        pub(crate) fn set_shape(
            &mut self,
            hash: u64,
            rgba: &[u8],
            orig_w: u16,
            orig_h: u16,
            hotspot_x: u16,
            hotspot_y: u16,
            scale_x: f32,
            scale_y: f32,
        ) -> bool {
            let (Some(hwnd), Some(active)) = (self.hwnd, self.active.as_ref().cloned()) else {
                return false;
            };
            let (tw, th, thx, thy) =
                super::target_cursor_dimensions(orig_w, orig_h, hotspot_x, hotspot_y, scale_x, scale_y);
            let key = (hash, tw, th);
            if !self.cache.contains_key(&key) {
                if self.cache.len() >= MAX_CACHED_CURSORS {
                    // 绝不能销毁当前正在使用的 HCURSOR。
                    self.clear_active();
                    self.cache.clear();
                }
                let Some(handle) = create_hcursor_from_rgba(rgba, orig_w, orig_h, tw, th, thx, thy)
                else {
                    self.clear_active();
                    return false;
                };
                self.cache.insert(key, handle);
            }
            let Some(entry) = self.cache.get(&key) else {
                self.clear_active();
                return false;
            };
            let handle = entry.0;
            let prev = active.swap(handle, Ordering::AcqRel);
            if prev != handle {
                unsafe {
                    SetCursor(handle as HCURSOR);
                    PostMessageW(
                        hwnd as HWND,
                        WM_SETCURSOR,
                        hwnd as WPARAM,
                        HTCLIENT as LPARAM,
                    );
                }
            }
            true
        }

        pub(crate) fn clear_active(&mut self) {
            let (Some(hwnd), Some(active)) = (self.hwnd, self.active.as_ref()) else {
                return;
            };
            if active.swap(0, Ordering::AcqRel) != 0 {
                unsafe {
                    PostMessageW(
                        hwnd as HWND,
                        WM_SETCURSOR,
                        hwnd as WPARAM,
                        HTCLIENT as LPARAM,
                    );
                }
            }
        }

        pub(crate) fn clear_cache(&mut self) {
            self.clear_active();
            self.cache.clear();
        }
    }

    impl Drop for NativeCursorManager {
        fn drop(&mut self) {
            self.detach();
        }
    }

    #[cfg(test)]
    pub(crate) fn test_create_hcursor_from_rgba(
        rgba: &[u8],
        orig_w: u16,
        orig_h: u16,
        hotspot_x: u16,
        hotspot_y: u16,
    ) -> bool {
        create_hcursor_from_rgba(rgba, orig_w, orig_h, orig_w, orig_h, hotspot_x, hotspot_y)
            .is_some()
    }
}

#[cfg(not(windows))]
mod imp {
    #[derive(Default)]
    pub(crate) struct NativeCursorManager;

    impl NativeCursorManager {
        pub(crate) fn attach(&mut self, _hwnd: isize) {}

        pub(crate) fn is_supported(&self) -> bool {
            false
        }

        #[allow(clippy::too_many_arguments)]
        pub(crate) fn set_shape(
            &mut self,
            _hash: u64,
            _rgba: &[u8],
            _orig_w: u16,
            _orig_h: u16,
            _hotspot_x: u16,
            _hotspot_y: u16,
            _scale_x: f32,
            _scale_y: f32,
        ) -> bool {
            false
        }

        pub(crate) fn clear_active(&mut self) {}

        pub(crate) fn clear_cache(&mut self) {}
    }
}

pub(crate) use imp::NativeCursorManager;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_dimensions_keep_near_1x_size() {
        assert_eq!(target_cursor_dimensions(32, 32, 10, 8, 1.0, 1.0), (32, 32, 10, 8));
        assert_eq!(target_cursor_dimensions(32, 32, 10, 8, 1.05, 0.95), (32, 32, 10, 8));
        assert_eq!(target_cursor_dimensions(32, 32, 50, 50, 1.0, 1.0), (32, 32, 31, 31));
    }

    #[test]
    fn target_dimensions_scale_and_clamp() {
        // 32x32 缩小 0.5 倍 -> min_long 将其保持在清晰可读的 24x24。
        assert_eq!(target_cursor_dimensions(32, 32, 8, 8, 0.5, 0.5), (24, 24, 6, 6));
        // 64x64 缩小 0.5 倍 -> 32x32，热点同步缩放。
        assert_eq!(target_cursor_dimensions(64, 64, 20, 12, 0.5, 0.5), (32, 32, 10, 6));
        // 放大超过 128 -> 按宽高比钳制到 128。
        assert_eq!(target_cursor_dimensions(64, 32, 32, 16, 4.0, 4.0), (128, 64, 64, 32));
        // 零尺寸安全防护。
        assert_eq!(target_cursor_dimensions(0, 0, 0, 0, 1.0, 1.0), (1, 1, 0, 0));
    }

    #[test]
    fn visible_alpha_guard_rejects_empty_cursors() {
        let empty = vec![255, 255, 255, 0, 0, 0, 0, 0];
        assert!(!has_visible_alpha(&empty));
        let visible = vec![0, 0, 0, 0, 255, 255, 255, 255];
        assert!(has_visible_alpha(&visible));
    }

    #[cfg(windows)]
    #[test]
    fn windows_hcursor_creation_guards_alpha_and_succeeds_for_valid_rgba() {
        let empty = vec![0u8; 16 * 16 * 4];
        assert!(!imp::test_create_hcursor_from_rgba(&empty, 16, 16, 0, 0));

        let mut valid = vec![0u8; 16 * 16 * 4];
        // 在热点 (0, 0) 处绘制一个不透明白色像素
        valid[0..4].copy_from_slice(&[255, 255, 255, 255]);
        assert!(imp::test_create_hcursor_from_rgba(&valid, 16, 16, 0, 0));
    }
}
