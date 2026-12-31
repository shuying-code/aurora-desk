//! 被控端光标形状与位置采集（对应 Java 工程中的 `infrastructure.system` 层）。
//!
//! 为采集画面提供真实系统光标支持。
//! 现代控制端会自行合成光标：被控端每帧仅采样位置与可见性（一次轻量 `GetCursorInfo` 调用），
//! 仅在光标形状变化时将其渲染为 PNG。旧版控制端（浏览器、老版本客户端）仍沿用原路径：
//! 通过 [`overlay`] 将光标烧录进每一帧。

use image::RgbaImage; // 引入模块 image::RgbaImage

/// 按当前光标句柄缓存形状几何信息，使 `GetIconInfo` 仅在句柄真正变化时调用，而非每帧调用。
#[derive(Default)] // 派生常用特征实现
pub(crate) struct CursorGeometryCache { // 定义结构体 CursorGeometryCache
    handle: isize, // 字段/参数 handle
    width: u16, // 字段/参数 width
    height: u16, // 字段/参数 height
    hotspot_x: u16, // 字段/参数 hotspot_x
    hotspot_y: u16, // 字段/参数 hotspot_y
} // 结束代码块

/// 单次采集时的轻量光标观测结果（显示器局部坐标）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)] // 派生常用特征实现
pub(crate) struct CursorSample { // 定义结构体 CursorSample
    pub(crate) visible: bool, // 字段/参数 visible
    /// 热点在显示器局部物理像素中的位置（`pt - origin`）。
    pub(crate) x: i32, // 字段/参数 x
    pub(crate) y: i32, // 字段/参数 y
    pub(crate) handle: isize, // 字段/参数 handle
    pub(crate) width: u16, // 字段/参数 width
    pub(crate) height: u16, // 字段/参数 height
    pub(crate) hotspot_x: u16, // 字段/参数 hotspot_x
    pub(crate) hotspot_y: u16, // 字段/参数 hotspot_y
} // 结束代码块

impl CursorSample { // 实现方法或特征
    pub(crate) fn hash(&self) -> u64 { // 定义公开函数 hash
        cursor_hash( // 调用 cursor_hash
            self.handle, // 执行语句
            self.width, // 执行语句
            self.height, // 执行语句
            self.hotspot_x, // 执行语句
            self.hotspot_y, // 执行语句
        ) // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 已渲染完成、可发送给控制端的光标图元。
#[derive(Debug, Clone)] // 派生常用特征实现
pub(crate) struct CursorShapeData { // 定义结构体 CursorShapeData
    pub(crate) hash: u64, // 字段/参数 hash
    pub(crate) width: u16, // 字段/参数 width
    pub(crate) height: u16, // 字段/参数 height
    pub(crate) hotspot_x: u16, // 字段/参数 hotspot_x
    pub(crate) hotspot_y: u16, // 字段/参数 hotspot_y
    /// 采用直通（非预乘）alpha 的 RGBA PNG 数据。
    pub(crate) png: Vec<u8>, // 字段/参数 png
} // 结束代码块

pub(crate) fn cursor_hash( // 定义公开函数 cursor_hash
    handle: isize, // 字段/参数 handle
    width: u16, // 字段/参数 width
    height: u16, // 字段/参数 height
    hotspot_x: u16, // 字段/参数 hotspot_x
    hotspot_y: u16, // 字段/参数 hotspot_y
) -> u64 { // 执行语句
    // 对决定形状的元组计算 FNV-1a 哈希；即便偶发碰撞也只会多渲染一次，不会破坏状态。
    let mut hash = 0xcbf2_9ce4_8422_2325_u64; // 声明可变变量 hash
    for chunk in [ // 遍历循环
        handle as u64, // 执行语句
        u64::from(width), // 字段/参数 u64
        u64::from(height), // 字段/参数 u64
        u64::from(hotspot_x), // 字段/参数 u64
        u64::from(hotspot_y), // 字段/参数 u64
    ] { // 执行语句
        for byte in chunk.to_le_bytes() { // 遍历循环
            hash ^= u64::from(byte); // 执行语句
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3); // 赋值 hash
        } // 结束代码块
    } // 结束代码块
    hash // 执行语句
} // 结束代码块

/// 采样一次物理光标。开销极低：仅读取位置与缓存的几何信息，此路径不渲染光标位图。
#[cfg(target_os = "windows")] // 条件编译属性
pub(crate) fn sample( // 定义公开函数 sample
    origin_x: i32, // 字段/参数 origin_x
    origin_y: i32, // 字段/参数 origin_y
    cache: &mut CursorGeometryCache, // 字段/参数 cache
) -> Option<CursorSample> { // 执行语句
    use std::ffi::c_void; // 引入模块 std::ffi::c_void

    use windows_sys::Win32::Graphics::Gdi::{GetObjectW, BITMAP, HGDIOBJ}; // 引入模块 windows_sys::Win32::Graphics::Gdi::
    use windows_sys::Win32::UI::HiDpi::{ // 引入模块 windows_sys::Win32::UI::HiDpi::
        SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, // 构造或分支 SetThreadDpiAwarenessContext
    }; // 结束代码块
    use windows_sys::Win32::UI::WindowsAndMessaging::{ // 引入模块 windows_sys::Win32::UI::WindowsAndMes...
        CopyIcon, DestroyIcon, GetCursorInfo, GetIconInfo, CURSORINFO, ICONINFO, // 构造或分支 CopyIcon
    }; // 结束代码块

    struct DpiGuard { // 定义结构体 DpiGuard
        previous: windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT, // 字段/参数 previous
    } // 结束代码块
    impl Drop for DpiGuard { // 实现方法或特征
        fn drop(&mut self) { // 定义函数 drop
            unsafe { // 不安全代码块
                SetThreadDpiAwarenessContext(self.previous); // 调用 SetThreadDpiAwarenessContext
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
    let _guard = DpiGuard { // 绑定变量 _guard
        previous: unsafe { // 字段/参数 previous
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) // 调用 SetThreadDpiAwarenessContext
        }, // 结束代码块
    }; // 结束代码块

    unsafe { // 不安全代码块
        let mut info: CURSORINFO = std::mem::zeroed(); // 声明可变变量 info
        info.cbSize = std::mem::size_of::<CURSORINFO>() as u32; // 赋值 info.cbSize
        if GetCursorInfo(&mut info) == 0 { // 条件判断
            return None; // 返回结果
        } // 结束代码块
        let handle = info.hCursor as isize; // 绑定变量 handle
        if handle == 0 { // 条件判断
            return None; // 返回结果
        } // 结束代码块
        if cache.handle != handle { // 条件判断
            let icon = CopyIcon(info.hCursor); // 绑定变量 icon
            if icon.is_null() { // 条件判断
                return None; // 返回结果
            } // 结束代码块
            let mut icon_info: ICONINFO = std::mem::zeroed(); // 声明可变变量 icon_info
            let ok = GetIconInfo(icon, &mut icon_info) != 0; // 绑定变量 ok
            let mut bitmap: BITMAP = std::mem::zeroed(); // 声明可变变量 bitmap
            let color_size = GetObjectW( // 绑定变量 color_size
                icon_info.hbmColor as HGDIOBJ, // 执行语句
                std::mem::size_of::<BITMAP>() as i32, // 字段/参数 std
                &mut bitmap as *mut BITMAP as *mut c_void, // 执行语句
            ); // 执行语句
            let (width, height) = if color_size != 0 { // 解构绑定变量
                (bitmap.bmWidth, bitmap.bmHeight) // 执行语句
            } else if ok // 否则若满足条件
                && GetObjectW( // 执行语句
                    icon_info.hbmMask as HGDIOBJ, // 执行语句
                    std::mem::size_of::<BITMAP>() as i32, // 字段/参数 std
                    &mut bitmap as *mut BITMAP as *mut c_void, // 执行语句
                ) != 0 // 执行语句
            { // 开始代码块
                // 单色旧光标把 AND/XOR 两层掩码叠在同一张位图里，高是光标两倍。
                (bitmap.bmWidth, bitmap.bmHeight / 2) // 执行语句
            } else { // 否则分支
                (0, 0) // 执行语句
            }; // 结束代码块
            if ok && width > 0 && height > 0 && width <= 512 && height <= 512 { // 条件判断
                cache.handle = handle; // 赋值 cache.handle
                cache.width = width as u16; // 赋值 cache.width
                cache.height = height as u16; // 赋值 cache.height
                cache.hotspot_x = icon_info.xHotspot.clamp(0, 512) as u16; // 赋值 cache.hotspot_x
                cache.hotspot_y = icon_info.yHotspot.clamp(0, 512) as u16; // 赋值 cache.hotspot_y
            } // 结束代码块
            if !icon_info.hbmColor.is_null() { // 条件判断
                windows_sys::Win32::Graphics::Gdi::DeleteObject(icon_info.hbmColor); // 字段/参数 windows_sys
            } // 结束代码块
            if !icon_info.hbmMask.is_null() { // 条件判断
                windows_sys::Win32::Graphics::Gdi::DeleteObject(icon_info.hbmMask); // 字段/参数 windows_sys
            } // 结束代码块
            DestroyIcon(icon); // 调用 DestroyIcon
            if cache.handle != handle { // 条件判断
                return None; // 返回结果
            } // 结束代码块
        } // 结束代码块
        Some(CursorSample { // 构造有值选项
            visible: info.flags != 0, // 字段/参数 visible
            x: info.ptScreenPos.x - origin_x, // 字段/参数 x
            y: info.ptScreenPos.y - origin_y, // 字段/参数 y
            handle, // 传入或列举 handle
            width: cache.width, // 字段/参数 width
            height: cache.height, // 字段/参数 height
            hotspot_x: cache.hotspot_x, // 字段/参数 hotspot_x
            hotspot_y: cache.hotspot_y, // 字段/参数 hotspot_y
        }) // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 将当前光标图元渲染为 PNG（仅执行一次）。只在形状哈希变化时调用，GDI 开销分摊到整个会话。
#[cfg(target_os = "windows")] // 条件编译属性
pub(crate) fn render(sample: &CursorSample) -> Option<CursorShapeData> { // 定义公开函数 render
    use std::ffi::c_void; // 引入模块 std::ffi::c_void

    use windows_sys::Win32::Graphics::Gdi::{ // 引入模块 windows_sys::Win32::Graphics::Gdi::
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC, // 构造或分支 CreateCompatibleDC
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ, // 构造或分支 SelectObject
    }; // 结束代码块
    use windows_sys::Win32::UI::HiDpi::{ // 引入模块 windows_sys::Win32::UI::HiDpi::
        SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, // 构造或分支 SetThreadDpiAwarenessContext
    }; // 结束代码块
    use windows_sys::Win32::UI::WindowsAndMessaging::{ // 引入模块 windows_sys::Win32::UI::WindowsAndMes...
        CopyIcon, DestroyIcon, DrawIconEx, DI_NORMAL, // 构造或分支 CopyIcon
    }; // 结束代码块

    struct DpiGuard { // 定义结构体 DpiGuard
        previous: windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT, // 字段/参数 previous
    } // 结束代码块
    impl Drop for DpiGuard { // 实现方法或特征
        fn drop(&mut self) { // 定义函数 drop
            unsafe { // 不安全代码块
                SetThreadDpiAwarenessContext(self.previous); // 调用 SetThreadDpiAwarenessContext
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
    let _guard = DpiGuard { // 绑定变量 _guard
        previous: unsafe { // 字段/参数 previous
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) // 调用 SetThreadDpiAwarenessContext
        }, // 结束代码块
    }; // 结束代码块

    let (width, height) = (u32::from(sample.width), u32::from(sample.height)); // 解构绑定变量
    if width == 0 || height == 0 { // 条件判断
        return None; // 返回结果
    } // 结束代码块
    unsafe { // 不安全代码块
        let screen_dc = GetDC(std::ptr::null_mut()); // 绑定变量 screen_dc
        if screen_dc.is_null() { // 条件判断
            return None; // 返回结果
        } // 结束代码块
        let mem_dc = CreateCompatibleDC(screen_dc); // 绑定变量 mem_dc
        if mem_dc.is_null() { // 条件判断
            ReleaseDC(std::ptr::null_mut(), screen_dc); // 调用 ReleaseDC
            return None; // 返回结果
        } // 结束代码块
        let mut bmi: BITMAPINFO = std::mem::zeroed(); // 声明可变变量 bmi
        bmi.bmiHeader = BITMAPINFOHEADER { // 赋值 bmi.bmiHeader
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, // 执行语句
            biWidth: width as i32, // 执行语句
            biHeight: -(height as i32), // 执行语句
            biPlanes: 1, // 执行语句
            biBitCount: 32, // 执行语句
            biCompression: BI_RGB, // 执行语句
            ..std::mem::zeroed() // 链式调用
        }; // 结束代码块
        let mut bits: *mut c_void = std::ptr::null_mut(); // 声明可变变量 bits
        let dib = CreateDIBSection( // 绑定变量 dib
            mem_dc, // 传入或列举 mem_dc
            &bmi, // 执行语句
            DIB_RGB_COLORS, // 构造或分支 DIB_RGB_COLORS
            &mut bits, // 执行语句
            std::ptr::null_mut(), // 字段/参数 std
            0, // 执行语句
        ); // 执行语句
        if dib.is_null() || bits.is_null() { // 条件判断
            DeleteDC(mem_dc); // 调用 DeleteDC
            ReleaseDC(std::ptr::null_mut(), screen_dc); // 调用 ReleaseDC
            return None; // 返回结果
        } // 结束代码块
        let previous = SelectObject(mem_dc, dib as HGDIOBJ); // 绑定变量 previous
        let icon = CopyIcon(sample.handle as windows_sys::Win32::UI::WindowsAndMessaging::HICON); // 绑定变量 icon
        let drawn = DrawIconEx( // 绑定变量 drawn
            mem_dc, // 传入或列举 mem_dc
            0, // 执行语句
            0, // 执行语句
            icon, // 传入或列举 icon
            width as i32, // 执行语句
            height as i32, // 执行语句
            0, // 执行语句
            std::ptr::null_mut(), // 字段/参数 std
            DI_NORMAL, // 构造或分支 DI_NORMAL
        ); // 执行语句
        GdiFlush(); // 调用 GdiFlush
        SelectObject(mem_dc, previous); // 调用 SelectObject
        let mut encoded = None; // 声明可变变量 encoded
        if drawn != 0 { // 条件判断
            let buffer = // 绑定变量 buffer
                std::slice::from_raw_parts(bits as *const u8, (width * height * 4) as usize); // 字段/参数 std
            encoded = encode_cursor_png(buffer, width, height); // 赋值 encoded
        } // 结束代码块
        if !icon.is_null() { // 条件判断
            DestroyIcon(icon); // 调用 DestroyIcon
        } // 结束代码块
        DeleteObject(dib as HGDIOBJ); // 调用 DeleteObject
        DeleteDC(mem_dc); // 调用 DeleteDC
        ReleaseDC(std::ptr::null_mut(), screen_dc); // 调用 ReleaseDC
        encoded.map(|png| CursorShapeData { // 执行语句
            hash: sample.hash(), // 字段/参数 hash
            width: sample.width, // 字段/参数 width
            height: sample.height, // 字段/参数 height
            hotspot_x: sample.hotspot_x, // 字段/参数 hotspot_x
            hotspot_y: sample.hotspot_y, // 字段/参数 hotspot_y
            png, // 传入或列举 png
        }) // 结束代码块
    } // 结束代码块
} // 结束代码块

#[cfg(target_os = "windows")] // 条件编译属性
fn encode_cursor_png(premultiplied_bgra: &[u8], width: u32, height: u32) -> Option<Vec<u8>> { // 定义函数 encode_cursor_png
    use image::codecs::png::PngEncoder; // 引入模块 image::codecs::png::PngEncoder
    use image::{ColorType, ImageEncoder}; // 引入模块 image::

    // DrawIconEx 输出预乘 alpha 的 BGRA；PNG 需要非预乘 RGBA。
    let unpremultiply = |channel: u8, alpha: u32| -> u8 { // 绑定变量 unpremultiply
        if alpha == 0 { // 条件判断
            0 // 执行语句
        } else if alpha == 255 { // 否则若满足条件
            channel // 执行语句
        } else { // 否则分支
            (u32::from(channel) * 255 / alpha).min(255) as u8 // 执行语句
        } // 结束代码块
    }; // 结束代码块
    let mut straight = Vec::with_capacity(premultiplied_bgra.len()); // 声明可变变量 straight
    for pixel in premultiplied_bgra.chunks_exact(4) { // 遍历循环
        let alpha = u32::from(pixel[3]); // 绑定变量 alpha
        straight.push(unpremultiply(pixel[2], alpha)); // 执行语句
        straight.push(unpremultiply(pixel[1], alpha)); // 执行语句
        straight.push(unpremultiply(pixel[0], alpha)); // 执行语句
        straight.push(pixel[3]); // 执行语句
    } // 结束代码块
    let mut buffer = Vec::new(); // 声明可变变量 buffer
    PngEncoder::new(&mut buffer) // 执行语句
        .write_image(&straight, width, height, ColorType::Rgba8.into()) // 调用方法 write_image
        .ok()?; // 调用方法 ok
    Some(buffer) // 构造有值选项
} // 结束代码块

/// 按显示器原点将当前物理光标绘制进 `pixels`。
///
/// 仅用于不支持光标元数据的控制端（浏览器及早于光标通道协议的旧对端）。
#[cfg(target_os = "windows")] // 条件编译属性
pub(crate) fn overlay(pixels: &mut RgbaImage, origin_x: i32, origin_y: i32) { // 定义公开函数 overlay
    use std::ffi::c_void; // 引入模块 std::ffi::c_void

    use windows_sys::Win32::Graphics::Gdi::{ // 引入模块 windows_sys::Win32::Graphics::Gdi::
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, GetObjectW, // 构造或分支 CreateCompatibleDC
        ReleaseDC, SelectObject, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, // 构造或分支 ReleaseDC
        HBITMAP, HGDIOBJ, // 构造或分支 HBITMAP
    }; // 结束代码块
    use windows_sys::Win32::UI::HiDpi::{ // 引入模块 windows_sys::Win32::UI::HiDpi::
        SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, // 构造或分支 SetThreadDpiAwarenessContext
    }; // 结束代码块
    use windows_sys::Win32::UI::WindowsAndMessaging::{ // 引入模块 windows_sys::Win32::UI::WindowsAndMes...
        CopyIcon, DestroyIcon, DrawIconEx, GetCursorInfo, GetIconInfo, CURSORINFO, DI_NORMAL, // 构造或分支 CopyIcon
        ICONINFO, // 构造或分支 ICONINFO
    }; // 结束代码块

    struct DpiAwarenessGuard { // 定义结构体 DpiAwarenessGuard
        previous: windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT, // 字段/参数 previous
    } // 结束代码块
    impl Drop for DpiAwarenessGuard { // 实现方法或特征
        fn drop(&mut self) { // 定义函数 drop
            unsafe { // 不安全代码块
                SetThreadDpiAwarenessContext(self.previous); // 调用 SetThreadDpiAwarenessContext
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
    let _guard = DpiAwarenessGuard { // 绑定变量 _guard
        previous: unsafe { // 字段/参数 previous
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) // 调用 SetThreadDpiAwarenessContext
        }, // 结束代码块
    }; // 结束代码块

    let (frame_width, frame_height) = pixels.dimensions(); // 解构绑定变量
    if frame_width == 0 || frame_height == 0 { // 条件判断
        return; // 返回结果
    } // 结束代码块
    let release_icon = |hbm_color: HBITMAP, hbm_mask: HBITMAP, icon| unsafe { // 绑定变量 release_icon
        if !hbm_color.is_null() { // 条件判断
            DeleteObject(hbm_color); // 调用 DeleteObject
        } // 结束代码块
        if !hbm_mask.is_null() { // 条件判断
            DeleteObject(hbm_mask); // 调用 DeleteObject
        } // 结束代码块
        DestroyIcon(icon); // 调用 DestroyIcon
    }; // 结束代码块

    unsafe { // 不安全代码块
        let mut info: CURSORINFO = std::mem::zeroed(); // 声明可变变量 info
        info.cbSize = std::mem::size_of::<CURSORINFO>() as u32; // 赋值 info.cbSize
        if GetCursorInfo(&mut info) == 0 || info.flags == 0 { // 条件判断
            return; // 返回结果
        } // 结束代码块
        let icon = CopyIcon(info.hCursor); // 绑定变量 icon
        if icon.is_null() { // 条件判断
            return; // 返回结果
        } // 结束代码块
        let mut icon_info: ICONINFO = std::mem::zeroed(); // 声明可变变量 icon_info
        if GetIconInfo(icon, &mut icon_info) == 0 { // 条件判断
            DestroyIcon(icon); // 调用 DestroyIcon
            return; // 返回结果
        } // 结束代码块
        let mut bitmap: BITMAP = std::mem::zeroed(); // 声明可变变量 bitmap
        let color_size = GetObjectW( // 绑定变量 color_size
            icon_info.hbmColor as HGDIOBJ, // 执行语句
            std::mem::size_of::<BITMAP>() as i32, // 字段/参数 std
            &mut bitmap as *mut BITMAP as *mut c_void, // 执行语句
        ); // 执行语句
        let (w, h) = if color_size != 0 { // 解构绑定变量
            (bitmap.bmWidth, bitmap.bmHeight) // 执行语句
        } else if GetObjectW( // 否则若满足条件
            icon_info.hbmMask as HGDIOBJ, // 执行语句
            std::mem::size_of::<BITMAP>() as i32, // 字段/参数 std
            &mut bitmap as *mut BITMAP as *mut c_void, // 执行语句
        ) != 0 // 执行语句
        { // 开始代码块
            (bitmap.bmWidth, bitmap.bmHeight / 2) // 执行语句
        } else { // 否则分支
            release_icon(icon_info.hbmColor, icon_info.hbmMask, icon); // 调用 release_icon
            return; // 返回结果
        }; // 结束代码块
        if w <= 0 || h <= 0 || w > 512 || h > 512 { // 条件判断
            release_icon(icon_info.hbmColor, icon_info.hbmMask, icon); // 调用 release_icon
            return; // 返回结果
        } // 结束代码块
        let screen_dc = GetDC(std::ptr::null_mut()); // 绑定变量 screen_dc
        if screen_dc.is_null() { // 条件判断
            release_icon(icon_info.hbmColor, icon_info.hbmMask, icon); // 调用 release_icon
            return; // 返回结果
        } // 结束代码块
        let mem_dc = CreateCompatibleDC(screen_dc); // 绑定变量 mem_dc
        if mem_dc.is_null() { // 条件判断
            ReleaseDC(std::ptr::null_mut(), screen_dc); // 调用 ReleaseDC
            release_icon(icon_info.hbmColor, icon_info.hbmMask, icon); // 调用 release_icon
            return; // 返回结果
        } // 结束代码块
        let mut bmi: BITMAPINFO = std::mem::zeroed(); // 声明可变变量 bmi
        bmi.bmiHeader = BITMAPINFOHEADER { // 赋值 bmi.bmiHeader
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, // 执行语句
            biWidth: w, // 执行语句
            biHeight: -h, // 执行语句
            biPlanes: 1, // 执行语句
            biBitCount: 32, // 执行语句
            biCompression: BI_RGB, // 执行语句
            ..std::mem::zeroed() // 链式调用
        }; // 结束代码块
        let mut bits: *mut c_void = std::ptr::null_mut(); // 声明可变变量 bits
        let dib = CreateDIBSection( // 绑定变量 dib
            mem_dc, // 传入或列举 mem_dc
            &bmi, // 执行语句
            DIB_RGB_COLORS, // 构造或分支 DIB_RGB_COLORS
            &mut bits, // 执行语句
            std::ptr::null_mut(), // 字段/参数 std
            0, // 执行语句
        ); // 执行语句
        if dib.is_null() || bits.is_null() { // 条件判断
            DeleteDC(mem_dc); // 调用 DeleteDC
            ReleaseDC(std::ptr::null_mut(), screen_dc); // 调用 ReleaseDC
            release_icon(icon_info.hbmColor, icon_info.hbmMask, icon); // 调用 release_icon
            return; // 返回结果
        } // 结束代码块
        let previous = SelectObject(mem_dc, dib as HGDIOBJ); // 绑定变量 previous
        let drawn = DrawIconEx(mem_dc, 0, 0, icon, w, h, 0, std::ptr::null_mut(), DI_NORMAL); // 绑定变量 drawn
        GdiFlush(); // 调用 GdiFlush
        SelectObject(mem_dc, previous); // 调用 SelectObject
        let icon_x = info.ptScreenPos.x - origin_x - icon_info.xHotspot as i32; // 绑定变量 icon_x
        let icon_y = info.ptScreenPos.y - origin_y - icon_info.yHotspot as i32; // 绑定变量 icon_y
        if drawn != 0 { // 条件判断
            let buffer = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize); // 绑定变量 buffer
            for row in 0..h { // 遍历循环
                let dst_y = icon_y + row; // 绑定变量 dst_y
                if dst_y < 0 || dst_y >= frame_height as i32 { // 条件判断
                    continue; // 跳过本轮继续循环
                } // 结束代码块
                for col in 0..w { // 遍历循环
                    let dst_x = icon_x + col; // 绑定变量 dst_x
                    if dst_x < 0 || dst_x >= frame_width as i32 { // 条件判断
                        continue; // 跳过本轮继续循环
                    } // 结束代码块
                    let offset = ((row * w + col) * 4) as usize; // 绑定变量 offset
                    let alpha = u32::from(buffer[offset + 3]); // 绑定变量 alpha
                    if alpha == 0 { // 条件判断
                        continue; // 跳过本轮继续循环
                    } // 结束代码块
                    let pixel = pixels.get_pixel_mut(dst_x as u32, dst_y as u32); // 绑定变量 pixel
                    let out = &mut pixel.0; // 绑定变量 out
                    let dst_channels = [u32::from(out[0]), u32::from(out[1]), u32::from(out[2])]; // 绑定变量 dst_channels
                    let src = [ // 绑定变量 src
                        u32::from(buffer[offset + 2]), // 字段/参数 u32
                        u32::from(buffer[offset + 1]), // 字段/参数 u32
                        u32::from(buffer[offset]), // 字段/参数 u32
                    ]; // 执行语句
                    for channel in 0..3 { // 遍历循环
                        out[channel] = // 赋值 out[channel]
                            (src[channel] + dst_channels[channel] * (255 - alpha) / 255) as u8; // 执行语句
                    } // 结束代码块
                    out[3] = 255; // 赋值 out[3]
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
        DeleteObject(dib as HGDIOBJ); // 调用 DeleteObject
        DeleteDC(mem_dc); // 调用 DeleteDC
        ReleaseDC(std::ptr::null_mut(), screen_dc); // 调用 ReleaseDC
        release_icon(icon_info.hbmColor, icon_info.hbmMask, icon); // 调用 release_icon
    } // 结束代码块
} // 结束代码块

#[cfg(not(target_os = "windows"))] // 条件编译属性
pub(crate) fn sample( // 定义公开函数 sample
    _origin_x: i32, // 字段/参数 _origin_x
    _origin_y: i32, // 字段/参数 _origin_y
    _cache: &mut CursorGeometryCache, // 字段/参数 _cache
) -> Option<CursorSample> { // 执行语句
    None // 空选项值
} // 结束代码块

#[cfg(not(target_os = "windows"))] // 条件编译属性
pub(crate) fn render(_sample: &CursorSample) -> Option<CursorShapeData> { // 定义公开函数 render
    None // 空选项值
} // 结束代码块

#[cfg(not(target_os = "windows"))] // 条件编译属性
pub(crate) fn overlay(_pixels: &mut RgbaImage, _origin_x: i32, _origin_y: i32) {} // 定义公开函数 overlay
