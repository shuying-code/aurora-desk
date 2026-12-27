//! 屏幕帧脏矩形变化检测（对应 Java 工程中的 `infrastructure.system` 层）。
//!
//! 基于图块分区的局部帧变化检测。
//! 与经典远程桌面产品一样，仅编码并传输像素实际发生变化的图块。
//! 传输帧按 [`DIRTY_TILE`] 网格遍历，所有脏图块的包围盒即作为更新矩形。
//! `DIRTY_TILE` 为 8 的倍数，因此矩形边缘始终对齐 JPEG 宏块边界，避免补丁在控制端渗色到相邻块。

use aurora_common::proto::FrameRectInfo;
use image::RgbaImage;

/// 图块边长（像素）。64 可被 8（JPEG 块大小）整除，并将光标级变化限制在一个或少数几个图块内。
/// 采集阶段在全分辨率下遍历该网格，使局部变化只映射到小的传输帧补丁，而无需缩放整张画布。
pub const DIRTY_TILE: u32 = 64;

/// 局部更新占画布面积的最大百分比；超过该阈值后，直接编码并发送全帧更划算。
pub const DIRTY_RECT_MAX_PERCENT: u64 = 65;

/// 返回 `previous` 与 `current` 之间所有存在差异图块的图块对齐包围盒；
/// 若两帧像素完全相同则返回 `None`。
///
/// 两幅图像尺寸必须一致；尺寸不匹配时返回 `None`，通知调用方改为发送全帧。
pub fn changed_region(previous: Option<&RgbaImage>, current: &RgbaImage) -> Option<FrameRectInfo> {
    let previous = previous?;
    if previous.dimensions() != current.dimensions() {
        return None;
    }
    let (width, height) = current.dimensions();
    let tile = DIRTY_TILE as usize;
    let bytes_per_row = width as usize * 4;
    let previous_raw = previous.as_raw();
    let current_raw = current.as_raw();
    let mut min_x = u32::MAX;
    let mut min_y = u32::MAX;
    let mut max_x = 0_u32;
    let mut max_y = 0_u32;
    let mut any_dirty = false;
    let mut tile_y = 0_usize;
    while tile_y < height as usize {
        let tile_height = tile.min(height as usize - tile_y);
        let mut tile_x = 0_usize;
        while tile_x < width as usize {
            let tile_width = tile.min(width as usize - tile_x);
            let dirty = (0..tile_height).any(|row| {
                let start = (tile_y + row) * bytes_per_row + tile_x * 4;
                let end = start + tile_width * 4;
                previous_raw[start..end] != current_raw[start..end]
            });
            if dirty {
                any_dirty = true;
                min_x = min_x.min(tile_x as u32);
                min_y = min_y.min(tile_y as u32);
                max_x = max_x.max((tile_x + tile_width) as u32);
                max_y = max_y.max((tile_y + tile_height) as u32);
            }
            tile_x += tile_width;
        }
        tile_y += tile_height;
    }
    any_dirty.then(|| FrameRectInfo {
        frame_width: width,
        frame_height: height,
        x: min_x,
        y: min_y,
        width: max_x - min_x,
        height: max_y - min_y,
    })
}

/// 判断对 `rect` 进行局部更新编码是否比编码整个 `frame_width` × `frame_height` 画布更划算。
pub fn rect_is_worth_encoding(frame_width: u32, frame_height: u32, rect: FrameRectInfo) -> bool {
    if rect.width == 0
        || rect.height == 0
        || (rect.x == 0 && rect.y == 0 && rect.width >= frame_width && rect.height >= frame_height)
    {
        return false;
    }
    let frame_area = u64::from(frame_width) * u64::from(frame_height);
    let rect_area = u64::from(rect.width) * u64::from(rect.height);
    rect_area.saturating_mul(100) < frame_area.saturating_mul(DIRTY_RECT_MAX_PERCENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn blank(width: u32, height: u32, color: Rgba<u8>) -> RgbaImage {
        RgbaImage::from_pixel(width, height, color)
    }

    #[test]
    fn identical_frames_have_no_dirty_region() {
        let frame = {
            let mut image = blank(256, 128, Rgba([10, 20, 30, 255]));
            image.put_pixel(7, 7, Rgba([200, 100, 50, 255]));
            image
        };
        assert_eq!(changed_region(Some(&frame), &frame), None);
    }

    #[test]
    fn missing_or_mismatched_previous_yields_no_region() {
        let current = blank(128, 128, Rgba([1, 2, 3, 255]));
        assert_eq!(changed_region(None, &current), None);
        let other = blank(256, 256, Rgba([1, 2, 3, 255]));
        assert_eq!(changed_region(Some(&other), &current), None);
    }

    #[test]
    fn single_pixel_change_marks_one_tile() {
        let previous = blank(256, 256, Rgba([0, 0, 0, 255]));
        let mut current = previous.clone();
        current.put_pixel(100, 100, Rgba([255, 255, 255, 255]));
        let rect = changed_region(Some(&previous), &current).unwrap();
        assert_eq!((rect.x, rect.y), (64, 64));
        assert_eq!((rect.width, rect.height), (64, 64));
        assert_eq!((rect.frame_width, rect.frame_height), (256, 256));
    }

    #[test]
    fn change_spanning_tiles_returns_the_union_box() {
        let previous = blank(512, 512, Rgba([0, 0, 0, 255]));
        let mut current = previous.clone();
        current.put_pixel(63, 64, Rgba([255, 255, 255, 255]));
        current.put_pixel(200, 300, Rgba([255, 255, 255, 255]));
        let rect = changed_region(Some(&previous), &current).unwrap();
        assert_eq!((rect.x, rect.y), (0, 64));
        assert_eq!((rect.width, rect.height), (256, 256));
    }

    #[test]
    fn dirty_tiles_at_the_bottom_right_edge_are_clamped() {
        let previous = blank(100, 100, Rgba([0, 0, 0, 255]));
        let mut current = previous.clone();
        current.put_pixel(99, 99, Rgba([255, 255, 255, 255]));
        let rect = changed_region(Some(&previous), &current).unwrap();
        assert_eq!((rect.x, rect.y), (64, 64));
        assert_eq!((rect.width, rect.height), (36, 36));
    }

    #[test]
    fn rect_threshold_decides_between_partial_and_full() {
        let partial = FrameRectInfo {
            frame_width: 1280,
            frame_height: 720,
            x: 0,
            y: 0,
            width: 640,
            height: 360,
        };
        assert!(rect_is_worth_encoding(1280, 720, partial));
        let large = FrameRectInfo {
            frame_width: 1280,
            frame_height: 720,
            x: 0,
            y: 0,
            width: 1280,
            height: 560,
        };
        assert!(!rect_is_worth_encoding(1280, 720, large));
        let whole = FrameRectInfo {
            frame_width: 1280,
            frame_height: 720,
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
        };
        assert!(!rect_is_worth_encoding(1280, 720, whole));
        let empty = FrameRectInfo {
            frame_width: 1280,
            frame_height: 720,
            x: 64,
            y: 64,
            width: 0,
            height: 64,
        };
        assert!(!rect_is_worth_encoding(1280, 720, empty));
    }
}
