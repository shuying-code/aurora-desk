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
#[allow(dead_code)] // 忽略指定编译警告
pub(crate) fn target_cursor_dimensions( // 定义公开函数 target_cursor_dimensions
    orig_w: u16, // 字段/参数 orig_w
    orig_h: u16, // 字段/参数 orig_h
    hotspot_x: u16, // 字段/参数 hotspot_x
    hotspot_y: u16, // 字段/参数 hotspot_y
    scale_x: f32, // 字段/参数 scale_x
    scale_y: f32, // 字段/参数 scale_y
) -> (u16, u16, u16, u16) { // 执行语句
    if orig_w == 0 || orig_h == 0 { // 条件判断
        return (1, 1, 0, 0); // 返回结果
    } // 结束代码块
    let sx = if scale_x.is_finite() && scale_x > 0.0 { // 绑定变量 sx
        scale_x // 执行语句
    } else { // 否则分支
        1.0 // 执行语句
    }; // 结束代码块
    let sy = if scale_y.is_finite() && scale_y > 0.0 { // 绑定变量 sy
        scale_y // 执行语句
    } else { // 否则分支
        1.0 // 执行语句
    }; // 结束代码块
    let raw_w = f32::from(orig_w) * sx; // 绑定变量 raw_w
    let raw_h = f32::from(orig_h) * sy; // 绑定变量 raw_h
    let near_1x = (0.9..=1.1).contains(&(raw_w / f32::from(orig_w))) // 绑定变量 near_1x
        && (0.9..=1.1).contains(&(raw_h / f32::from(orig_h))); // 执行语句
    if near_1x && orig_w <= 128 && orig_h <= 128 { // 条件判断
        return ( // 返回结果
            orig_w, // 传入或列举 orig_w
            orig_h, // 传入或列举 orig_h
            hotspot_x.min(orig_w.saturating_sub(1)), // 执行语句
            hotspot_y.min(orig_h.saturating_sub(1)), // 执行语句
        ); // 执行语句
    } // 结束代码块

    let min_long = f32::from(orig_w.max(orig_h).min(24).max(16)); // 绑定变量 min_long
    let max_long = 128.0_f32; // 绑定变量 max_long
    let raw_long = raw_w.max(raw_h).max(1.0); // 绑定变量 raw_long
    let clamp_factor = if raw_long < min_long { // 绑定变量 clamp_factor
        min_long / raw_long // 执行语句
    } else if raw_long > max_long { // 否则若满足条件
        max_long / raw_long // 执行语句
    } else { // 否则分支
        1.0 // 执行语句
    }; // 结束代码块
    let target_w = (raw_w * clamp_factor).round().clamp(1.0, 128.0) as u16; // 绑定变量 target_w
    let target_h = (raw_h * clamp_factor).round().clamp(1.0, 128.0) as u16; // 绑定变量 target_h
    let target_hx = (f32::from(hotspot_x) * (f32::from(target_w) / f32::from(orig_w))) // 绑定变量 target_hx
        .round() // 调用方法 round
        .clamp(0.0, f32::from(target_w.saturating_sub(1))) as u16; // 调用方法 clamp
    let target_hy = (f32::from(hotspot_y) * (f32::from(target_h) / f32::from(orig_h))) // 绑定变量 target_hy
        .round() // 调用方法 round
        .clamp(0.0, f32::from(target_h.saturating_sub(1))) as u16; // 调用方法 clamp
    (target_w, target_h, target_hx, target_hy) // 执行语句
} // 结束代码块

/// 当至少存在一个 RGBA 像素的 alpha 通道非零时返回 `true`。
///
/// Windows 会将 alpha 字节全为零的 32 位光标 DIB 视为旧版单色掩码光标，导致不可见或渲染损坏。
#[allow(dead_code)] // 忽略指定编译警告
pub(crate) fn has_visible_alpha(rgba: &[u8]) -> bool { // 定义公开函数 has_visible_alpha
    rgba.chunks_exact(4).any(|px| px[3] != 0) // 执行语句
} // 结束代码块

#[cfg(windows)] // 条件编译属性
mod imp { // 声明子模块 imp
    use std::collections::HashMap; // 引入模块 std::collections::HashMap
    use std::ffi::c_void; // 引入模块 std::ffi::c_void
    use std::sync::{ // 引入模块 std::sync::
        atomic::{AtomicIsize, Ordering}, // 字段/参数 atomic
        Arc, Mutex, OnceLock, // 构造或分支 Arc
    }; // 结束代码块

    use image::{imageops::FilterType, RgbaImage}; // 引入模块 image::
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM}; // 引入模块 windows_sys::Win32::Foundation::
    use windows_sys::Win32::Graphics::Gdi::{ // 引入模块 windows_sys::Win32::Graphics::Gdi::
        CreateBitmap, CreateDIBSection, DeleteObject, GetDC, ReleaseDC, BITMAPINFO, // 构造或分支 CreateBitmap
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ, // 构造或分支 BITMAPINFOHEADER
    }; // 结束代码块
    use windows_sys::Win32::UI::WindowsAndMessaging::{ // 引入模块 windows_sys::Win32::UI::WindowsAndMes...
        CallWindowProcW, CreateIconIndirect, DestroyIcon, PostMessageW, SetCursor, // 构造或分支 CallWindowProcW
        GWLP_WNDPROC, HCURSOR, HICON, HTCLIENT, ICONINFO, WM_NCDESTROY, WM_SETCURSOR, WNDPROC, // 构造或分支 GWLP_WNDPROC
    }; // 结束代码块

    #[cfg(target_pointer_width = "64")] // 条件编译属性
    use windows_sys::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW as set_window_long_ptr; // 引入模块 windows_sys::Win32::UI::WindowsAndMes...
    #[cfg(target_pointer_width = "32")] // 条件编译属性
    use windows_sys::Win32::UI::WindowsAndMessaging::SetWindowLongW as set_window_long_ptr; // 引入模块 windows_sys::Win32::UI::WindowsAndMes...

    const MAX_CACHED_CURSORS: usize = 64; // 定义常量 MAX_CACHED_CURSORS

    struct HookEntry { // 定义结构体 HookEntry
        orig_wndproc: isize, // 字段/参数 orig_wndproc
        active_hcursor: Arc<AtomicIsize>, // 字段/参数 active_hcursor
    } // 结束代码块

    static HOOKS: OnceLock<Mutex<HashMap<isize, HookEntry>>> = OnceLock::new(); // 定义静态变量 HOOKS

    fn hooks() -> &'static Mutex<HashMap<isize, HookEntry>> { // 定义函数 hooks
        HOOKS.get_or_init(|| Mutex::new(HashMap::new())) // 执行语句
    } // 结束代码块

    struct HcursorHandle(isize); // 定义结构体 HcursorHandle

    impl Drop for HcursorHandle { // 实现方法或特征
        fn drop(&mut self) { // 定义函数 drop
            if self.0 != 0 { // 条件判断
                unsafe { // 不安全代码块
                    DestroyIcon(self.0 as HICON); // 调用 DestroyIcon
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    #[cfg(target_pointer_width = "64")] // 条件编译属性
    unsafe fn set_wndproc(hwnd: HWND, proc: isize) -> isize { // 定义函数 set_wndproc
        set_window_long_ptr(hwnd, GWLP_WNDPROC, proc) // 调用 set_window_long_ptr
    } // 结束代码块

    #[cfg(target_pointer_width = "32")] // 条件编译属性
    unsafe fn set_wndproc(hwnd: HWND, proc: isize) -> isize { // 定义函数 set_wndproc
        set_window_long_ptr(hwnd, GWLP_WNDPROC, proc as i32) as isize // 调用 set_window_long_ptr
    } // 结束代码块

    unsafe extern "system" fn cursor_wndproc( // 定义函数 cursor_wndproc
        hwnd: HWND, // 字段/参数 hwnd
        msg: u32, // 字段/参数 msg
        wparam: WPARAM, // 字段/参数 wparam
        lparam: LPARAM, // 字段/参数 lparam
    ) -> LRESULT { // 执行语句
        let key = hwnd as isize; // 绑定变量 key
        if msg == WM_SETCURSOR && (lparam as u32 & 0xFFFF) == HTCLIENT { // 条件判断
            let active = hooks() // 绑定变量 active
                .lock() // 调用方法 lock
                .ok() // 调用方法 ok
                .and_then(|map| map.get(&key).map(|entry| entry.active_hcursor.clone())); // 映射转换值
            if let Some(active) = active { // 模式匹配条件分支
                let hcursor = active.load(Ordering::Acquire); // 绑定变量 hcursor
                if hcursor != 0 { // 条件判断
                    SetCursor(hcursor as HCURSOR); // 调用 SetCursor
                    return 1; // 返回结果
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块

        let orig = if msg == WM_NCDESTROY { // 绑定变量 orig
            let removed = hooks().lock().ok().and_then(|mut map| map.remove(&key)); // 绑定变量 removed
            if let Some(entry) = removed { // 模式匹配条件分支
                if entry.orig_wndproc != 0 { // 条件判断
                    set_wndproc(hwnd, entry.orig_wndproc); // 调用 set_wndproc
                } // 结束代码块
                entry.orig_wndproc // 执行语句
            } else { // 否则分支
                0 // 执行语句
            } // 结束代码块
        } else { // 否则分支
            hooks() // 调用 hooks
                .lock() // 调用方法 lock
                .ok() // 调用方法 ok
                .and_then(|map| map.get(&key).map(|entry| entry.orig_wndproc)) // 映射转换值
                .unwrap_or(0) // 调用方法 unwrap_or
        }; // 结束代码块

        let wndproc: WNDPROC = if orig != 0 { // 绑定变量 wndproc
            Some(std::mem::transmute::< // 构造有值选项
                isize, // 传入或列举 isize
                unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT, // 不安全代码块
            >(orig)) // 执行语句
        } else { // 否则分支
            None // 空选项值
        }; // 结束代码块
        CallWindowProcW(wndproc, hwnd, msg, wparam, lparam) // 调用 CallWindowProcW
    } // 结束代码块

    fn create_hcursor_from_rgba( // 定义函数 create_hcursor_from_rgba
        rgba: &[u8], // 字段/参数 rgba
        orig_w: u16, // 字段/参数 orig_w
        orig_h: u16, // 字段/参数 orig_h
        target_w: u16, // 字段/参数 target_w
        target_h: u16, // 字段/参数 target_h
        target_hx: u16, // 字段/参数 target_hx
        target_hy: u16, // 字段/参数 target_hy
    ) -> Option<HcursorHandle> { // 执行语句
        if orig_w == 0 || orig_h == 0 || target_w == 0 || target_h == 0 { // 条件判断
            return None; // 返回结果
        } // 结束代码块
        let expected_len = usize::from(orig_w) // 绑定变量 expected_len
            .checked_mul(usize::from(orig_h))? // 调用方法 checked_mul
            .checked_mul(4)?; // 调用方法 checked_mul
        if rgba.len() != expected_len || !super::has_visible_alpha(rgba) { // 条件判断
            return None; // 返回结果
        } // 结束代码块

        let resized_buf; // 绑定变量 resized_buf
        let pixels: &[u8] = if (target_w, target_h) != (orig_w, orig_h) { // 绑定变量 pixels
            let image = RgbaImage::from_raw(u32::from(orig_w), u32::from(orig_h), rgba.to_vec())?; // 绑定变量 image
            let resized = image::imageops::resize( // 绑定变量 resized
                &image, // 执行语句
                u32::from(target_w), // 字段/参数 u32
                u32::from(target_h), // 字段/参数 u32
                FilterType::Triangle, // 执行语句
            ); // 执行语句
            resized_buf = resized.into_raw(); // 赋值 resized_buf
            if !super::has_visible_alpha(&resized_buf) { // 条件判断
                return None; // 返回结果
            } // 结束代码块
            &resized_buf // 执行语句
        } else { // 否则分支
            rgba // 执行语句
        }; // 结束代码块

        let w = i32::from(target_w); // 绑定变量 w
        let h = i32::from(target_h); // 绑定变量 h
        unsafe { // 不安全代码块
            let screen_dc = GetDC(std::ptr::null_mut()); // 绑定变量 screen_dc
            if screen_dc.is_null() { // 条件判断
                return None; // 返回结果
            } // 结束代码块
            let bmi = BITMAPINFO { // 绑定变量 bmi
                bmiHeader: BITMAPINFOHEADER { // 执行语句
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, // 执行语句
                    biWidth: w, // 执行语句
                    biHeight: -h, // 自顶向下 DIB
                    biPlanes: 1, // 执行语句
                    biBitCount: 32, // 执行语句
                    biCompression: BI_RGB, // 执行语句
                    ..std::mem::zeroed() // 链式调用
                }, // 结束代码块
                ..std::mem::zeroed() // 链式调用
            }; // 结束代码块
            let mut bits: *mut c_void = std::ptr::null_mut(); // 声明可变变量 bits
            let hbm_color: HBITMAP = CreateDIBSection( // 绑定变量 hbm_color
                screen_dc, // 传入或列举 screen_dc
                &bmi, // 执行语句
                DIB_RGB_COLORS, // 构造或分支 DIB_RGB_COLORS
                &mut bits, // 执行语句
                std::ptr::null_mut(), // 字段/参数 std
                0, // 执行语句
            ); // 执行语句
            if hbm_color.is_null() || bits.is_null() { // 条件判断
                if !hbm_color.is_null() { // 条件判断
                    DeleteObject(hbm_color as HGDIOBJ); // 调用 DeleteObject
                } // 结束代码块
                ReleaseDC(std::ptr::null_mut(), screen_dc); // 调用 ReleaseDC
                return None; // 返回结果
            } // 结束代码块

            // 将直通 RGBA 复制为直通 BGRA（Windows 要求非预乘 BGRA）。
            let dst = std::slice::from_raw_parts_mut(bits as *mut u8, pixels.len()); // 绑定变量 dst
            for (src_px, dst_px) in pixels.chunks_exact(4).zip(dst.chunks_exact_mut(4)) { // 遍历循环
                dst_px[0] = src_px[2]; // 赋值 dst_px[0]
                dst_px[1] = src_px[1]; // 赋值 dst_px[1]
                dst_px[2] = src_px[0]; // 赋值 dst_px[2]
                dst_px[3] = src_px[3]; // 赋值 dst_px[3]
            } // 结束代码块

            // CreateIconIndirect 所需的按 WORD 对齐的全零 1-bpp 单色掩码。
            let mask_stride = ((usize::from(target_w) + 15) / 16) * 2; // 绑定变量 mask_stride
            let mask_bits = vec![0u8; mask_stride * usize::from(target_h)]; // 绑定变量 mask_bits
            let hbm_mask: HBITMAP = CreateBitmap(w, h, 1, 1, mask_bits.as_ptr().cast()); // 绑定变量 hbm_mask
            let mut result = None; // 声明可变变量 result
            if !hbm_mask.is_null() { // 条件判断
                let icon_info = ICONINFO { // 绑定变量 icon_info
                    fIcon: 0, // 光标而非图标
                    xHotspot: u32::from(target_hx), // 执行语句
                    yHotspot: u32::from(target_hy), // 执行语句
                    hbmMask: hbm_mask, // 执行语句
                    hbmColor: hbm_color, // 执行语句
                }; // 结束代码块
                let handle = CreateIconIndirect(&icon_info); // 绑定变量 handle
                if !handle.is_null() { // 条件判断
                    result = Some(HcursorHandle(handle as isize)); // 赋值 result
                } // 结束代码块
                DeleteObject(hbm_mask as HGDIOBJ); // 调用 DeleteObject
            } // 结束代码块
            DeleteObject(hbm_color as HGDIOBJ); // 调用 DeleteObject
            ReleaseDC(std::ptr::null_mut(), screen_dc); // 调用 ReleaseDC
            result // 执行语句
        } // 结束代码块
    } // 结束代码块

    pub struct NativeCursorManager { // 定义结构体 NativeCursorManager
        hwnd: Option<isize>, // 字段/参数 hwnd
        active: Option<Arc<AtomicIsize>>, // 字段/参数 active
        cache: HashMap<(u64, u16, u16), HcursorHandle>, // 字段/参数 cache
    } // 结束代码块

    impl Default for NativeCursorManager { // 实现方法或特征
        fn default() -> Self { // 定义函数 default
            Self { // 构造或分支 Self
                hwnd: None, // 字段/参数 hwnd
                active: None, // 字段/参数 active
                cache: HashMap::new(), // 字段/参数 cache
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    impl NativeCursorManager { // 实现方法或特征
        pub fn attach(&mut self, hwnd: isize) { // 定义公开函数 attach
            if hwnd == 0 || self.hwnd == Some(hwnd) { // 条件判断
                return; // 返回结果
            } // 结束代码块
            self.detach(); // 调用 detach
            let active = Arc::new(AtomicIsize::new(0)); // 绑定变量 active
            let mut map = match hooks().lock() { // 声明可变变量 map
                Ok(map) => map, // 返回成功结果
                Err(_) => return, // 返回错误结果
            }; // 结束代码块
            if let Some(existing) = map.get(&hwnd) { // 模式匹配条件分支
                self.hwnd = Some(hwnd); // 赋值 self.hwnd
                self.active = Some(existing.active_hcursor.clone()); // 赋值 self.active
                return; // 返回结果
            } // 结束代码块
            let proc_addr = cursor_wndproc as *const () as isize; // 绑定变量 proc_addr
            let orig = unsafe { set_wndproc(hwnd as HWND, proc_addr) }; // 绑定变量 orig
            if orig == 0 { // 条件判断
                return; // 返回结果
            } // 结束代码块
            map.insert( // 执行语句
                hwnd, // 传入或列举 hwnd
                HookEntry { // 构造或分支 HookEntry
                    orig_wndproc: orig, // 字段/参数 orig_wndproc
                    active_hcursor: active.clone(), // 字段/参数 active_hcursor
                }, // 结束代码块
            ); // 执行语句
            self.hwnd = Some(hwnd); // 赋值 self.hwnd
            self.active = Some(active); // 赋值 self.active
        } // 结束代码块

        fn detach(&mut self) { // 定义函数 detach
            self.clear_active(); // 调用 clear_active
            self.cache.clear(); // 执行语句
            let Some(hwnd) = self.hwnd.take() else { // 绑定变量 Some
                self.active = None; // 赋值 self.active
                return; // 返回结果
            }; // 结束代码块
            self.active = None; // 赋值 self.active
            if let Ok(mut map) = hooks().lock() { // 模式匹配条件分支
                if let Some(entry) = map.remove(&hwnd) { // 模式匹配条件分支
                    if entry.orig_wndproc != 0 { // 条件判断
                        unsafe { // 不安全代码块
                            set_wndproc(hwnd as HWND, entry.orig_wndproc); // 调用 set_wndproc
                        } // 结束代码块
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块

        pub fn is_supported(&self) -> bool { // 定义公开函数 is_supported
            self.hwnd.is_some() && self.active.is_some() // 执行语句
        } // 结束代码块

        #[allow(clippy::too_many_arguments)] // 忽略指定编译警告
        pub fn set_shape( // 定义公开函数 set_shape
            &mut self, // 执行语句
            hash: u64, // 字段/参数 hash
            rgba: &[u8], // 字段/参数 rgba
            orig_w: u16, // 字段/参数 orig_w
            orig_h: u16, // 字段/参数 orig_h
            hotspot_x: u16, // 字段/参数 hotspot_x
            hotspot_y: u16, // 字段/参数 hotspot_y
            scale_x: f32, // 字段/参数 scale_x
            scale_y: f32, // 字段/参数 scale_y
        ) -> bool { // 执行语句
            let (Some(hwnd), Some(active)) = (self.hwnd, self.active.as_ref().cloned()) else { // 解构绑定变量
                return false; // 返回结果
            }; // 结束代码块
            let (tw, th, thx, thy) = // 解构绑定变量
                super::target_cursor_dimensions(orig_w, orig_h, hotspot_x, hotspot_y, scale_x, scale_y); // 字段/参数 super
            let key = (hash, tw, th); // 绑定变量 key
            if !self.cache.contains_key(&key) { // 条件判断
                if self.cache.len() >= MAX_CACHED_CURSORS { // 条件判断
                    // 绝不能销毁当前正在使用的 HCURSOR。
                    self.clear_active(); // 调用 clear_active
                    self.cache.clear(); // 执行语句
                } // 结束代码块
                let Some(handle) = create_hcursor_from_rgba(rgba, orig_w, orig_h, tw, th, thx, thy) // 绑定变量 Some
                else { // 否则分支
                    self.clear_active(); // 调用 clear_active
                    return false; // 返回结果
                }; // 结束代码块
                self.cache.insert(key, handle); // 执行语句
            } // 结束代码块
            let Some(entry) = self.cache.get(&key) else { // 绑定变量 Some
                self.clear_active(); // 调用 clear_active
                return false; // 返回结果
            }; // 结束代码块
            let handle = entry.0; // 绑定变量 handle
            let prev = active.swap(handle, Ordering::AcqRel); // 绑定变量 prev
            if prev != handle { // 条件判断
                unsafe { // 不安全代码块
                    SetCursor(handle as HCURSOR); // 调用 SetCursor
                    PostMessageW( // 调用 PostMessageW
                        hwnd as HWND, // 执行语句
                        WM_SETCURSOR, // 构造或分支 WM_SETCURSOR
                        hwnd as WPARAM, // 执行语句
                        HTCLIENT as LPARAM, // 执行语句
                    ); // 执行语句
                } // 结束代码块
            } // 结束代码块
            true // 布尔常量值
        } // 结束代码块

        pub fn clear_active(&mut self) { // 定义公开函数 clear_active
            let (Some(hwnd), Some(active)) = (self.hwnd, self.active.as_ref()) else { // 解构绑定变量
                return; // 返回结果
            }; // 结束代码块
            if active.swap(0, Ordering::AcqRel) != 0 { // 条件判断
                unsafe { // 不安全代码块
                    PostMessageW( // 调用 PostMessageW
                        hwnd as HWND, // 执行语句
                        WM_SETCURSOR, // 构造或分支 WM_SETCURSOR
                        hwnd as WPARAM, // 执行语句
                        HTCLIENT as LPARAM, // 执行语句
                    ); // 执行语句
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块

        pub fn clear_cache(&mut self) { // 定义公开函数 clear_cache
            self.clear_active(); // 调用 clear_active
            self.cache.clear(); // 执行语句
        } // 结束代码块
    } // 结束代码块

    impl Drop for NativeCursorManager { // 实现方法或特征
        fn drop(&mut self) { // 定义函数 drop
            self.detach(); // 调用 detach
        } // 结束代码块
    } // 结束代码块

    #[cfg(test)] // 仅测试环境编译
    pub(crate) fn test_create_hcursor_from_rgba( // 定义公开函数 test_create_hcursor_from_rgba
        rgba: &[u8], // 字段/参数 rgba
        orig_w: u16, // 字段/参数 orig_w
        orig_h: u16, // 字段/参数 orig_h
        hotspot_x: u16, // 字段/参数 hotspot_x
        hotspot_y: u16, // 字段/参数 hotspot_y
    ) -> bool { // 执行语句
        create_hcursor_from_rgba(rgba, orig_w, orig_h, orig_w, orig_h, hotspot_x, hotspot_y) // 调用 create_hcursor_from_rgba
            .is_some() // 调用方法 is_some
    } // 结束代码块
} // 结束代码块

#[cfg(not(windows))] // 条件编译属性
mod imp { // 声明子模块 imp
    #[derive(Default)] // 派生常用特征实现
    pub struct NativeCursorManager; // 定义结构体 NativeCursorManager

    impl NativeCursorManager { // 实现方法或特征
        pub fn attach(&mut self, _hwnd: isize) {} // 定义公开函数 attach

        pub fn is_supported(&self) -> bool { // 定义公开函数 is_supported
            false // 布尔常量值
        } // 结束代码块

        #[allow(clippy::too_many_arguments)] // 忽略指定编译警告
        pub fn set_shape( // 定义公开函数 set_shape
            &mut self, // 执行语句
            _hash: u64, // 字段/参数 _hash
            _rgba: &[u8], // 字段/参数 _rgba
            _orig_w: u16, // 字段/参数 _orig_w
            _orig_h: u16, // 字段/参数 _orig_h
            _hotspot_x: u16, // 字段/参数 _hotspot_x
            _hotspot_y: u16, // 字段/参数 _hotspot_y
            _scale_x: f32, // 字段/参数 _scale_x
            _scale_y: f32, // 字段/参数 _scale_y
        ) -> bool { // 执行语句
            false // 布尔常量值
        } // 结束代码块

        pub fn clear_active(&mut self) {} // 定义公开函数 clear_active

        pub fn clear_cache(&mut self) {} // 定义公开函数 clear_cache
    } // 结束代码块
} // 结束代码块

pub use imp::NativeCursorManager; // 引入模块 imp::NativeCursorManager

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn target_dimensions_keep_near_1x_size() { // 定义函数 target_dimensions_keep_near_1x_size
        assert_eq!(target_cursor_dimensions(32, 32, 10, 8, 1.0, 1.0), (32, 32, 10, 8)); // 断言校验结果
        assert_eq!(target_cursor_dimensions(32, 32, 10, 8, 1.05, 0.95), (32, 32, 10, 8)); // 断言校验结果
        assert_eq!(target_cursor_dimensions(32, 32, 50, 50, 1.0, 1.0), (32, 32, 31, 31)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn target_dimensions_scale_and_clamp() { // 定义函数 target_dimensions_scale_and_clamp
        // 32x32 缩小 0.5 倍 -> min_long 将其保持在清晰可读的 24x24。
        assert_eq!(target_cursor_dimensions(32, 32, 8, 8, 0.5, 0.5), (24, 24, 6, 6)); // 断言校验结果
        // 64x64 缩小 0.5 倍 -> 32x32，热点同步缩放。
        assert_eq!(target_cursor_dimensions(64, 64, 20, 12, 0.5, 0.5), (32, 32, 10, 6)); // 断言校验结果
        // 放大超过 128 -> 按宽高比钳制到 128。
        assert_eq!(target_cursor_dimensions(64, 32, 32, 16, 4.0, 4.0), (128, 64, 64, 32)); // 断言校验结果
        // 零尺寸安全防护。
        assert_eq!(target_cursor_dimensions(0, 0, 0, 0, 1.0, 1.0), (1, 1, 0, 0)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn visible_alpha_guard_rejects_empty_cursors() { // 定义函数 visible_alpha_guard_rejects_empty_cursors
        let empty = vec![255, 255, 255, 0, 0, 0, 0, 0]; // 绑定变量 empty
        assert!(!has_visible_alpha(&empty)); // 断言校验结果
        let visible = vec![0, 0, 0, 0, 255, 255, 255, 255]; // 绑定变量 visible
        assert!(has_visible_alpha(&visible)); // 断言校验结果
    } // 结束代码块

    #[cfg(windows)] // 条件编译属性
    #[test] // 单元测试用例标记
    fn windows_hcursor_creation_guards_alpha_and_succeeds_for_valid_rgba() { // 定义函数 windows_hcursor_creation_guards_alpha_and_succeeds_for_valid_rgba
        let empty = vec![0u8; 16 * 16 * 4]; // 绑定变量 empty
        assert!(!imp::test_create_hcursor_from_rgba(&empty, 16, 16, 0, 0)); // 断言校验结果

        let mut valid = vec![0u8; 16 * 16 * 4]; // 声明可变变量 valid
        // 在热点 (0, 0) 处绘制一个不透明白色像素
        valid[0..4].copy_from_slice(&[255, 255, 255, 255]); // 执行语句
        assert!(imp::test_create_hcursor_from_rgba(&valid, 16, 16, 0, 0)); // 断言校验结果
    } // 结束代码块
} // 结束代码块
