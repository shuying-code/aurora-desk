//! 屏幕帧脏矩形变化检测（对应 Java 工程中的 `infrastructure.system` 层）。
//!
//! 基于图块分区的局部帧变化检测。
//! 与经典远程桌面产品一样，仅编码并传输像素实际发生变化的图块。
//! 传输帧按 [`DIRTY_TILE`] 网格遍历，所有脏图块的包围盒即作为更新矩形。
//! `DIRTY_TILE` 为 8 的倍数，因此矩形边缘始终对齐 JPEG 宏块边界，避免补丁在控制端渗色到相邻块。

use aurora_proto::proto::FrameRectInfo; // 引入模块 aurora_proto::proto::FrameRectInfo
use image::RgbaImage; // 引入模块 image::RgbaImage

/// 图块边长（像素）。64 可被 8（JPEG 块大小）整除，并将光标级变化限制在一个或少数几个图块内。
/// 采集阶段在全分辨率下遍历该网格，使局部变化只映射到小的传输帧补丁，而无需缩放整张画布。
pub const DIRTY_TILE: u32 = 64; // 定义常量 DIRTY_TILE

/// 局部更新占画布面积的最大百分比；超过该阈值后，直接编码并发送全帧更划算。
pub const DIRTY_RECT_MAX_PERCENT: u64 = 65; // 定义常量 DIRTY_RECT_MAX_PERCENT

/// 返回 `previous` 与 `current` 之间所有存在差异图块的图块对齐包围盒；
/// 若两帧像素完全相同则返回 `None`。
///
/// 两幅图像尺寸必须一致；尺寸不匹配时返回 `None`，通知调用方改为发送全帧。
pub fn changed_region(previous: Option<&RgbaImage>, current: &RgbaImage) -> Option<FrameRectInfo> { // 定义公开函数 changed_region
    let previous = previous?; // 绑定变量 previous
    if previous.dimensions() != current.dimensions() { // 条件判断
        return None; // 返回结果
    } // 结束代码块
    let (width, height) = current.dimensions(); // 解构绑定变量
    let tile = DIRTY_TILE as usize; // 绑定变量 tile
    let bytes_per_row = width as usize * 4; // 绑定变量 bytes_per_row
    let previous_raw = previous.as_raw(); // 绑定变量 previous_raw
    let current_raw = current.as_raw(); // 绑定变量 current_raw
    let mut min_x = u32::MAX; // 声明可变变量 min_x
    let mut min_y = u32::MAX; // 声明可变变量 min_y
    let mut max_x = 0_u32; // 声明可变变量 max_x
    let mut max_y = 0_u32; // 声明可变变量 max_y
    let mut any_dirty = false; // 声明可变变量 any_dirty
    let mut tile_y = 0_usize; // 声明可变变量 tile_y
    while tile_y < height as usize { // 条件循环
        let tile_height = tile.min(height as usize - tile_y); // 绑定变量 tile_height
        let mut tile_x = 0_usize; // 声明可变变量 tile_x
        while tile_x < width as usize { // 条件循环
            let tile_width = tile.min(width as usize - tile_x); // 绑定变量 tile_width
            let dirty = (0..tile_height).any(|row| { // 绑定变量 dirty
                let start = (tile_y + row) * bytes_per_row + tile_x * 4; // 绑定变量 start
                let end = start + tile_width * 4; // 绑定变量 end
                previous_raw[start..end] != current_raw[start..end] // 执行语句
            }); // 结束代码块
            if dirty { // 条件判断
                any_dirty = true; // 赋值 any_dirty
                min_x = min_x.min(tile_x as u32); // 赋值 min_x
                min_y = min_y.min(tile_y as u32); // 赋值 min_y
                max_x = max_x.max((tile_x + tile_width) as u32); // 赋值 max_x
                max_y = max_y.max((tile_y + tile_height) as u32); // 赋值 max_y
            } // 结束代码块
            tile_x += tile_width; // 执行语句
        } // 结束代码块
        tile_y += tile_height; // 执行语句
    } // 结束代码块
    any_dirty.then(|| FrameRectInfo { // 执行语句
        frame_width: width, // 字段/参数 frame_width
        frame_height: height, // 字段/参数 frame_height
        x: min_x, // 字段/参数 x
        y: min_y, // 字段/参数 y
        width: max_x - min_x, // 字段/参数 width
        height: max_y - min_y, // 字段/参数 height
    }) // 结束代码块
} // 结束代码块

/// 判断对 `rect` 进行局部更新编码是否比编码整个 `frame_width` × `frame_height` 画布更划算。
pub fn rect_is_worth_encoding(frame_width: u32, frame_height: u32, rect: FrameRectInfo) -> bool { // 定义公开函数 rect_is_worth_encoding
    if rect.width == 0 // 条件判断
        || rect.height == 0 // 执行语句
        || (rect.x == 0 && rect.y == 0 && rect.width >= frame_width && rect.height >= frame_height) // 执行语句
    { // 开始代码块
        return false; // 返回结果
    } // 结束代码块
    let frame_area = u64::from(frame_width) * u64::from(frame_height); // 绑定变量 frame_area
    let rect_area = u64::from(rect.width) * u64::from(rect.height); // 绑定变量 rect_area
    rect_area.saturating_mul(100) < frame_area.saturating_mul(DIRTY_RECT_MAX_PERCENT) // 执行语句
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*
    use image::Rgba; // 引入模块 image::Rgba

    fn blank(width: u32, height: u32, color: Rgba<u8>) -> RgbaImage { // 定义函数 blank
        RgbaImage::from_pixel(width, height, color) // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn identical_frames_have_no_dirty_region() { // 定义函数 identical_frames_have_no_dirty_region
        let frame = { // 绑定变量 frame
            let mut image = blank(256, 128, Rgba([10, 20, 30, 255])); // 声明可变变量 image
            image.put_pixel(7, 7, Rgba([200, 100, 50, 255])); // 执行语句
            image // 执行语句
        }; // 结束代码块
        assert_eq!(changed_region(Some(&frame), &frame), None); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn missing_or_mismatched_previous_yields_no_region() { // 定义函数 missing_or_mismatched_previous_yields_no_region
        let current = blank(128, 128, Rgba([1, 2, 3, 255])); // 绑定变量 current
        assert_eq!(changed_region(None, &current), None); // 断言校验结果
        let other = blank(256, 256, Rgba([1, 2, 3, 255])); // 绑定变量 other
        assert_eq!(changed_region(Some(&other), &current), None); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn single_pixel_change_marks_one_tile() { // 定义函数 single_pixel_change_marks_one_tile
        let previous = blank(256, 256, Rgba([0, 0, 0, 255])); // 绑定变量 previous
        let mut current = previous.clone(); // 声明可变变量 current
        current.put_pixel(100, 100, Rgba([255, 255, 255, 255])); // 执行语句
        let rect = changed_region(Some(&previous), &current).unwrap(); // 绑定变量 rect
        assert_eq!((rect.x, rect.y), (64, 64)); // 断言校验结果
        assert_eq!((rect.width, rect.height), (64, 64)); // 断言校验结果
        assert_eq!((rect.frame_width, rect.frame_height), (256, 256)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn change_spanning_tiles_returns_the_union_box() { // 定义函数 change_spanning_tiles_returns_the_union_box
        let previous = blank(512, 512, Rgba([0, 0, 0, 255])); // 绑定变量 previous
        let mut current = previous.clone(); // 声明可变变量 current
        current.put_pixel(63, 64, Rgba([255, 255, 255, 255])); // 执行语句
        current.put_pixel(200, 300, Rgba([255, 255, 255, 255])); // 执行语句
        let rect = changed_region(Some(&previous), &current).unwrap(); // 绑定变量 rect
        assert_eq!((rect.x, rect.y), (0, 64)); // 断言校验结果
        assert_eq!((rect.width, rect.height), (256, 256)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn dirty_tiles_at_the_bottom_right_edge_are_clamped() { // 定义函数 dirty_tiles_at_the_bottom_right_edge_are_clamped
        let previous = blank(100, 100, Rgba([0, 0, 0, 255])); // 绑定变量 previous
        let mut current = previous.clone(); // 声明可变变量 current
        current.put_pixel(99, 99, Rgba([255, 255, 255, 255])); // 执行语句
        let rect = changed_region(Some(&previous), &current).unwrap(); // 绑定变量 rect
        assert_eq!((rect.x, rect.y), (64, 64)); // 断言校验结果
        assert_eq!((rect.width, rect.height), (36, 36)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn rect_threshold_decides_between_partial_and_full() { // 定义函数 rect_threshold_decides_between_partial_and_full
        let partial = FrameRectInfo { // 绑定变量 partial
            frame_width: 1280, // 字段/参数 frame_width
            frame_height: 720, // 字段/参数 frame_height
            x: 0, // 字段/参数 x
            y: 0, // 字段/参数 y
            width: 640, // 字段/参数 width
            height: 360, // 字段/参数 height
        }; // 结束代码块
        assert!(rect_is_worth_encoding(1280, 720, partial)); // 断言校验结果
        let large = FrameRectInfo { // 绑定变量 large
            frame_width: 1280, // 字段/参数 frame_width
            frame_height: 720, // 字段/参数 frame_height
            x: 0, // 字段/参数 x
            y: 0, // 字段/参数 y
            width: 1280, // 字段/参数 width
            height: 560, // 字段/参数 height
        }; // 结束代码块
        assert!(!rect_is_worth_encoding(1280, 720, large)); // 断言校验结果
        let whole = FrameRectInfo { // 绑定变量 whole
            frame_width: 1280, // 字段/参数 frame_width
            frame_height: 720, // 字段/参数 frame_height
            x: 0, // 字段/参数 x
            y: 0, // 字段/参数 y
            width: 1280, // 字段/参数 width
            height: 720, // 字段/参数 height
        }; // 结束代码块
        assert!(!rect_is_worth_encoding(1280, 720, whole)); // 断言校验结果
        let empty = FrameRectInfo { // 绑定变量 empty
            frame_width: 1280, // 字段/参数 frame_width
            frame_height: 720, // 字段/参数 frame_height
            x: 64, // 字段/参数 x
            y: 64, // 字段/参数 y
            width: 0, // 字段/参数 width
            height: 64, // 字段/参数 height
        }; // 结束代码块
        assert!(!rect_is_worth_encoding(1280, 720, empty)); // 断言校验结果
    } // 结束代码块
} // 结束代码块
