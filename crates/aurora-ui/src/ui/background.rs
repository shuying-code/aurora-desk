//! GUI 基础组件（background.rs）（对应 Java 工程中的 `com.aurora.client.controller.gui.ui` 包）。

use std::time::{Duration, Instant}; // 引入模块 std::time::

use egui::{Color32, ColorImage, Context, Rect, TextureHandle, TextureOptions, Vec2}; // 引入模块 egui::

use aurora_client_core::repository::settings_repository::UiMaterial; // 引入模块 aurora_client_core::repository::setti...
use crate::theme; // 引入模块 crate::theme

const FROST_PIXEL_BUDGET: usize = 400_000; // 定义常量 FROST_PIXEL_BUDGET
const STAR_PIXEL_BUDGET: usize = 320_000; // 定义常量 STAR_PIXEL_BUDGET
const RESIZE_DEBOUNCE: Duration = Duration::from_millis(120); // 定义常量 RESIZE_DEBOUNCE

pub struct StarMistBackground { // 定义结构体 StarMistBackground
    texture: Option<TextureHandle>, // 字段/参数 texture
    size: Vec2, // 字段/参数 size
    observed_size: Vec2, // 字段/参数 observed_size
    dirty_since: Option<Instant>, // 字段/参数 dirty_since
} // 结束代码块

impl Default for StarMistBackground { // 实现方法或特征
    fn default() -> Self { // 定义函数 default
        Self { // 构造或分支 Self
            texture: None, // 字段/参数 texture
            size: Vec2::ZERO, // 字段/参数 size
            observed_size: Vec2::ZERO, // 字段/参数 observed_size
            dirty_since: None, // 字段/参数 dirty_since
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

pub struct FrostGlassBackground { // 定义结构体 FrostGlassBackground
    texture: Option<TextureHandle>, // 字段/参数 texture
    size: Vec2, // 字段/参数 size
    observed_size: Vec2, // 字段/参数 observed_size
    dirty_since: Option<Instant>, // 字段/参数 dirty_since
} // 结束代码块

impl Default for FrostGlassBackground { // 实现方法或特征
    fn default() -> Self { // 定义函数 default
        Self { // 构造或分支 Self
            texture: None, // 字段/参数 texture
            size: Vec2::ZERO, // 字段/参数 size
            observed_size: Vec2::ZERO, // 字段/参数 observed_size
            dirty_since: None, // 字段/参数 dirty_since
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

impl FrostGlassBackground { // 实现方法或特征
    pub fn paint(&mut self, ctx: &Context, material: UiMaterial) { // 定义公开函数 paint
        let screen = ctx.screen_rect(); // 绑定变量 screen
        if screen.width() < 2.0 || screen.height() < 2.0 { // 条件判断
            return; // 返回结果
        } // 结束代码块
        if material == UiMaterial::Solid { // 条件判断
            ctx.layer_painter(egui::LayerId::background()).rect_filled( // 执行语句
                screen, // 传入或列举 screen
                0.0, // 执行语句
                theme::FROST_GLASS_TOKENS.space_deep, // 字段/参数 theme
            ); // 执行语句
            return; // 返回结果
        } // 结束代码块
        let now = Instant::now(); // 绑定变量 now
        if (self.observed_size - screen.size()).length() > 2.0 { // 条件判断
            self.observed_size = screen.size(); // 赋值 self.observed_size
            self.dirty_since = Some(now); // 赋值 self.dirty_since
        } // 结束代码块
        let resized = (self.size - screen.size()).length() > 2.0; // 绑定变量 resized
        let settled = self // 绑定变量 settled
            .dirty_since // 调用方法 dirty_since
            .map(|since| now.duration_since(since) >= RESIZE_DEBOUNCE) // 映射转换值
            .unwrap_or(true); // 调用方法 unwrap_or
        if self.texture.is_none() || (resized && settled) { // 条件判断
            let image = make_frost_glass(screen.size()); // 绑定变量 image
            self.texture = // 赋值 self.texture
                Some(ctx.load_texture("frost-glass-background", image, TextureOptions::LINEAR)); // 构造有值选项
            self.size = screen.size(); // 赋值 self.size
            self.observed_size = screen.size(); // 赋值 self.observed_size
            self.dirty_since = None; // 赋值 self.dirty_since
        } // 结束代码块
        if let Some(texture) = &self.texture { // 模式匹配条件分支
            let tint = match material { // 绑定变量 tint
                UiMaterial::Mica => Color32::from_white_alpha(180), // 匹配分支处理
                _ => Color32::WHITE, // 匹配分支处理
            }; // 结束代码块
            ctx.layer_painter(egui::LayerId::background()).image( // 执行语句
                texture.id(), // 执行语句
                screen, // 传入或列举 screen
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), // 执行语句
                tint, // 传入或列举 tint
            ); // 执行语句
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

impl StarMistBackground { // 实现方法或特征
    pub fn paint(&mut self, ctx: &Context, material: UiMaterial) { // 定义公开函数 paint
        let screen = ctx.screen_rect(); // 绑定变量 screen
        if screen.width() < 2.0 || screen.height() < 2.0 { // 条件判断
            return; // 返回结果
        } // 结束代码块
        if material == UiMaterial::Solid { // 条件判断
            ctx.layer_painter(egui::LayerId::background()).rect_filled( // 执行语句
                screen, // 传入或列举 screen
                0.0, // 执行语句
                theme::SPACE_DEEP, // 字段/参数 theme
            ); // 执行语句
            return; // 返回结果
        } // 结束代码块
        let now = Instant::now(); // 绑定变量 now
        if (self.observed_size - screen.size()).length() > 2.0 { // 条件判断
            self.observed_size = screen.size(); // 赋值 self.observed_size
            self.dirty_since = Some(now); // 赋值 self.dirty_since
        } // 结束代码块
        let resized = (self.size - screen.size()).length() > 2.0; // 绑定变量 resized
        let settled = self // 绑定变量 settled
            .dirty_since // 调用方法 dirty_since
            .map(|since| now.duration_since(since) >= RESIZE_DEBOUNCE) // 映射转换值
            .unwrap_or(true); // 调用方法 unwrap_or
        if self.texture.is_none() || (resized && settled) { // 条件判断
            let image = make_star_mist(screen.size()); // 绑定变量 image
            self.texture = // 赋值 self.texture
                Some(ctx.load_texture("star-mist-background", image, TextureOptions::LINEAR)); // 构造有值选项
            self.size = screen.size(); // 赋值 self.size
            self.observed_size = screen.size(); // 赋值 self.observed_size
            self.dirty_since = None; // 赋值 self.dirty_since
        } // 结束代码块
        if let Some(texture) = &self.texture { // 模式匹配条件分支
            let tint = match material { // 绑定变量 tint
                UiMaterial::StarMist => Color32::WHITE, // 匹配分支处理
                UiMaterial::Mica => Color32::from_white_alpha(142), // 匹配分支处理
                UiMaterial::Solid => Color32::WHITE, // 匹配分支处理
            }; // 结束代码块
            ctx.layer_painter(egui::LayerId::background()).image( // 执行语句
                texture.id(), // 执行语句
                screen, // 传入或列举 screen
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), // 执行语句
                tint, // 传入或列举 tint
            ); // 执行语句
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

fn make_frost_glass(size: Vec2) -> ColorImage { // 定义函数 make_frost_glass
    let (width, height) = background_size( // 解构绑定变量
        size, // 传入或列举 size
        Vec2::new(0.72, 0.72), // 执行语句
        Vec2::new(360.0, 240.0), // 执行语句
        Vec2::new(1280.0, 920.0), // 执行语句
        FROST_PIXEL_BUDGET, // 构造或分支 FROST_PIXEL_BUDGET
    ); // 执行语句
    let mut pixels = vec![0_u8; width * height * 4]; // 声明可变变量 pixels
    let mut rng = Lcg::new(0xF205_7A11_2026); // 声明可变变量 rng

    for y in 0..height { // 遍历循环
        for x in 0..width { // 遍历循环
            let nx = x as f32 / width.max(1) as f32; // 绑定变量 nx
            let ny = y as f32 / height.max(1) as f32; // 绑定变量 ny
            let base = frost_base_color(nx, ny); // 绑定变量 base
            let mut r = base[0]; // 声明可变变量 r
            let mut g = base[1]; // 声明可变变量 g
            let mut b = base[2]; // 声明可变变量 b

            // 日光主光：左上角大片柔和白晕、右侧冷石墨边缘光以及一道柔和斜向光泽。
            let key = ((nx - 0.08) / 0.46).powi(2) + ((ny + 0.04) / 0.56).powi(2); // 绑定变量 key
            let key = (-key * 2.2).exp(); // 绑定变量 key
            r += 17.0 * key; // 执行语句
            g += 18.0 * key; // 执行语句
            b += 19.0 * key; // 执行语句

            let rim = ((nx - 0.94) / 0.34).powi(2) + ((ny - 0.82) / 0.44).powi(2); // 绑定变量 rim
            let rim = (-rim * 2.7).exp(); // 绑定变量 rim
            r -= 5.0 * rim; // 执行语句
            g -= 4.0 * rim; // 执行语句
            b -= 2.0 * rim; // 执行语句

            let sweep = nx * 0.78 + ny * 0.62 - 1.06; // 绑定变量 sweep
            let sweep = (-(sweep * sweep) * 150.0).exp(); // 绑定变量 sweep
            r += 6.0 * sweep; // 执行语句
            g += 6.0 * sweep; // 执行语句
            b += 7.0 * sweep; // 执行语句

            // 网格为极细制图底纹层，仅在大面积留白区域隐约可见；它是做减法而非霓虹叠层。
            let cell = 28_usize; // 绑定变量 cell
            let minor = (x % cell == 0) as u8 + (y % cell == 0) as u8; // 绑定变量 minor
            let major = (x % (cell * 4) == 0) as u8 + (y % (cell * 4) == 0) as u8; // 绑定变量 major
            let grid = minor as f32 * 0.55 + major as f32 * 0.55; // 绑定变量 grid
            r -= grid * 0.65; // 执行语句
            g -= grid * 0.72; // 执行语句
            b -= grid * 0.8; // 执行语句

            // 四选一扫描线颗粒纹理；无动画以保持远程会话帧率友好。
            if y % 4 == 0 { // 条件判断
                r -= 0.18; // 执行语句
                g -= 0.22; // 执行语句
                b -= 0.26; // 执行语句
            } // 结束代码块

            let dx = (nx - 0.5) * 1.45; // 绑定变量 dx
            let dy = (ny - 0.5) * 1.18; // 绑定变量 dy
            let vignette = (1.0 - (dx * dx + dy * dy) * 0.035).clamp(0.92, 1.0); // 绑定变量 vignette
            r *= vignette; // 执行语句
            g *= vignette; // 执行语句
            b *= vignette; // 执行语句

            let noise = (rng.next() * 3.2 - 1.6) as i16; // 绑定变量 noise
            let index = (y * width + x) * 4; // 绑定变量 index
            pixels[index] = (r as i16 + noise).clamp(0, 255) as u8; // 赋值 pixels[index]
            pixels[index + 1] = (g as i16 + noise).clamp(0, 255) as u8; // 赋值 pixels[index + 1]
            pixels[index + 2] = (b as i16 + noise).clamp(0, 255) as u8; // 赋值 pixels[index + 2]
            pixels[index + 3] = 242; // 赋值 pixels[index + 3]
        } // 结束代码块
    } // 结束代码块

    // 稀疏的灰色信号刻度，类似产品规格表上的对位标记。
    for _ in 0..42 { // 遍历循环
        let x = (rng.next() * (width.saturating_sub(24)) as f32) as usize; // 绑定变量 x
        let y = (rng.next() * height as f32) as usize; // 绑定变量 y
        let len = 4 + (rng.next() * 10.0) as usize; // 绑定变量 len
        let depth = 4 + (rng.next() * 8.0) as u8; // 绑定变量 depth
        for offset in 0..len { // 遍历循环
            let index = (y * width + x + offset) * 4; // 绑定变量 index
            if index + 3 < pixels.len() { // 条件判断
                pixels[index] = pixels[index].saturating_sub(depth); // 赋值 pixels[index]
                pixels[index + 1] = pixels[index + 1].saturating_sub(depth); // 赋值 pixels[index + 1]
                pixels[index + 2] = pixels[index + 2].saturating_sub(depth); // 赋值 pixels[index + 2]
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    ColorImage::from_rgba_unmultiplied([width, height], &pixels) // 执行语句
} // 结束代码块

fn frost_base_color(x: f32, y: f32) -> [f32; 3] { // 定义函数 frost_base_color
    let top = [252.0, 253.0, 254.0]; // 绑定变量 top
    let bottom = [240.0, 242.0, 246.0]; // 绑定变量 bottom
    let t = (x * 0.22 + y * 0.78).clamp(0.0, 1.0); // 绑定变量 t
    [ // 开始代码块
        top[0] + (bottom[0] - top[0]) * t, // 执行语句
        top[1] + (bottom[1] - top[1]) * t, // 执行语句
        top[2] + (bottom[2] - top[2]) * t, // 执行语句
    ] // 结束代码块
} // 结束代码块

fn make_star_mist(size: Vec2) -> ColorImage { // 定义函数 make_star_mist
    let (width, height) = background_size( // 解构绑定变量
        size, // 传入或列举 size
        Vec2::new(0.62, 0.62), // 执行语句
        Vec2::new(320.0, 220.0), // 执行语句
        Vec2::new(1100.0, 820.0), // 执行语句
        STAR_PIXEL_BUDGET, // 构造或分支 STAR_PIXEL_BUDGET
    ); // 执行语句
    let mut pixels = vec![0_u8; width * height * 4]; // 声明可变变量 pixels
    let mut rng = Lcg::new(0x51A7_2026_C0DE); // 声明可变变量 rng

    for y in 0..height { // 遍历循环
        for x in 0..width { // 遍历循环
            let nx = x as f32 / width.max(1) as f32; // 绑定变量 nx
            let ny = y as f32 / height.max(1) as f32; // 绑定变量 ny
            let base = base_color(nx, ny); // 绑定变量 base
            let mut r = base[0]; // 声明可变变量 r
            let mut g = base[1]; // 声明可变变量 g
            let mut b = base[2]; // 声明可变变量 b

            for blob in BLOBS { // 遍历循环
                let dx = (nx - blob.x) / blob.rx; // 绑定变量 dx
                let dy = (ny - blob.y) / blob.ry; // 绑定变量 dy
                let strength = (-(dx * dx + dy * dy) * 2.65).exp(); // 绑定变量 strength
                r += blob.color[0] as f32 * strength * blob.intensity; // 执行语句
                g += blob.color[1] as f32 * strength * blob.intensity; // 执行语句
                b += blob.color[2] as f32 * strength * blob.intensity; // 执行语句
            } // 结束代码块

            let dx = (nx - 0.5) * 1.55; // 绑定变量 dx
            let dy = (ny - 0.5) * 1.22; // 绑定变量 dy
            let vignette = (1.0 - (dx * dx + dy * dy) * 0.38).clamp(0.56, 1.0); // 绑定变量 vignette
            r *= vignette; // 执行语句
            g *= vignette; // 执行语句
            b *= vignette; // 执行语句

            let index = (y * width + x) * 4; // 绑定变量 index
            pixels[index] = r.clamp(0.0, 255.0) as u8; // 赋值 pixels[index]
            pixels[index + 1] = g.clamp(0.0, 255.0) as u8; // 赋值 pixels[index + 1]
            pixels[index + 2] = b.clamp(0.0, 255.0) as u8; // 赋值 pixels[index + 2]
            pixels[index + 3] = 255; // 赋值 pixels[index + 3]
        } // 结束代码块
    } // 结束代码块

    let star_count = ((width * height) / 5400).clamp(70, 150); // 绑定变量 star_count
    for _ in 0..star_count { // 遍历循环
        let x = (rng.next() * width as f32) as usize; // 绑定变量 x
        let y = (rng.next() * height as f32) as usize; // 绑定变量 y
        let brightness = 0.35 + rng.next() * 0.65; // 绑定变量 brightness
        let warm = rng.next(); // 绑定变量 warm
        let color = if warm < 0.10 { // 绑定变量 color
            [132.0, 240.0, 220.0] // 执行语句
        } else if warm < 0.28 { // 否则若满足条件
            [184.0, 194.0, 255.0] // 执行语句
        } else { // 否则分支
            [225.0, 244.0, 255.0] // 执行语句
        }; // 结束代码块
        add_star(&mut pixels, width, height, x, y, color, brightness); // 调用 add_star
    } // 结束代码块

    for y in 0..height { // 遍历循环
        for x in 0..width { // 遍历循环
            let noise = (rng.next() * 6.0 - 3.0) as i16; // 绑定变量 noise
            let index = (y * width + x) * 4; // 绑定变量 index
            for channel in 0..3 { // 遍历循环
                pixels[index + channel] = // 赋值 pixels[index + channel]
                    (pixels[index + channel] as i16 + noise).clamp(0, 255) as u8; // 执行语句
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    ColorImage::from_rgba_unmultiplied([width, height], &pixels) // 执行语句
} // 结束代码块

fn background_size( // 定义函数 background_size
    screen: Vec2, // 字段/参数 screen
    scale: Vec2, // 字段/参数 scale
    minimum: Vec2, // 字段/参数 minimum
    maximum: Vec2, // 字段/参数 maximum
    pixel_budget: usize, // 字段/参数 pixel_budget
) -> (usize, usize) { // 执行语句
    let width = (screen.x * scale.x).clamp(minimum.x, maximum.x); // 绑定变量 width
    let height = (screen.y * scale.y).clamp(minimum.y, maximum.y); // 绑定变量 height
    let pixels = width * height; // 绑定变量 pixels
    let (width, height) = if pixels > pixel_budget as f32 { // 解构绑定变量
        let factor = (pixel_budget as f32 / pixels).sqrt(); // 绑定变量 factor
        (width * factor, height * factor) // 执行语句
    } else { // 否则分支
        (width, height) // 执行语句
    }; // 结束代码块
    ( // 开始代码块
        (width.floor() as usize).max(1), // 执行语句
        (height.floor() as usize).max(1), // 执行语句
    ) // 结束代码块
} // 结束代码块

fn base_color(x: f32, y: f32) -> [f32; 3] { // 定义函数 base_color
    let top = [7.0, 11.0, 19.0]; // 绑定变量 top
    let bottom = [4.0, 7.0, 13.0]; // 绑定变量 bottom
    let t = (x * 0.14 + y * 0.86).clamp(0.0, 1.0); // 绑定变量 t
    [ // 开始代码块
        top[0] + (bottom[0] - top[0]) * t, // 执行语句
        top[1] + (bottom[1] - top[1]) * t, // 执行语句
        top[2] + (bottom[2] - top[2]) * t, // 执行语句
    ] // 结束代码块
} // 结束代码块

fn add_star( // 定义函数 add_star
    pixels: &mut [u8], // 字段/参数 pixels
    width: usize, // 字段/参数 width
    height: usize, // 字段/参数 height
    x: usize, // 字段/参数 x
    y: usize, // 字段/参数 y
    color: [f32; 3], // 字段/参数 color
    brightness: f32, // 字段/参数 brightness
) { // 执行语句
    for dy in -1_i32..=1 { // 遍历循环
        for dx in -1_i32..=1 { // 遍历循环
            let px = x as i32 + dx; // 绑定变量 px
            let py = y as i32 + dy; // 绑定变量 py
            if px < 0 || py < 0 || px >= width as i32 || py >= height as i32 { // 条件判断
                continue; // 跳过本轮继续循环
            } // 结束代码块
            let falloff = if dx == 0 && dy == 0 { 1.0 } else { 0.24 }; // 绑定变量 falloff
            let index = (py as usize * width + px as usize) * 4; // 绑定变量 index
            for channel in 0..3 { // 遍历循环
                pixels[index + channel] = (pixels[index + channel] as f32 // 赋值 pixels[index + channel]
                    + color[channel] * brightness * falloff) // 执行语句
                    .clamp(0.0, 255.0) as u8; // 调用方法 clamp
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

struct Blob { // 定义结构体 Blob
    x: f32, // 字段/参数 x
    y: f32, // 字段/参数 y
    rx: f32, // 字段/参数 rx
    ry: f32, // 字段/参数 ry
    color: [u8; 3], // 字段/参数 color
    intensity: f32, // 字段/参数 intensity
} // 结束代码块

const BLOBS: [Blob; 3] = [ // 定义常量 BLOBS
    Blob { // 构造或分支 Blob
        x: 0.03, // 字段/参数 x
        y: -0.08, // 字段/参数 y
        rx: 0.37, // 字段/参数 rx
        ry: 0.52, // 字段/参数 ry
        color: [58, 176, 255], // 字段/参数 color
        intensity: 0.30, // 字段/参数 intensity
    }, // 结束代码块
    Blob { // 构造或分支 Blob
        x: 0.98, // 字段/参数 x
        y: -0.04, // 字段/参数 y
        rx: 0.34, // 字段/参数 rx
        ry: 0.48, // 字段/参数 ry
        color: [136, 84, 255], // 字段/参数 color
        intensity: 0.28, // 字段/参数 intensity
    }, // 结束代码块
    Blob { // 构造或分支 Blob
        x: 0.52, // 字段/参数 x
        y: 1.08, // 字段/参数 y
        rx: 0.46, // 字段/参数 rx
        ry: 0.34, // 字段/参数 ry
        color: [32, 216, 178], // 字段/参数 color
        intensity: 0.14, // 字段/参数 intensity
    }, // 结束代码块
]; // 执行语句

struct Lcg(u64); // 定义结构体 Lcg

impl Lcg { // 实现方法或特征
    fn new(seed: u64) -> Self { // 定义函数 new
        Self(seed) // 调用 Self
    } // 结束代码块

    fn next(&mut self) -> f32 { // 定义函数 next
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1); // 赋值 self.0
        ((self.0 >> 33) as f32) / (((1_u64 << 31) - 1) as f32) // 执行语句
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn background_texture_stays_within_pixel_budget() { // 定义函数 background_texture_stays_within_pixel_budget
        let (width, height) = background_size( // 解构绑定变量
            Vec2::new(3840.0, 2160.0), // 执行语句
            Vec2::new(0.72, 0.72), // 执行语句
            Vec2::new(360.0, 240.0), // 执行语句
            Vec2::new(1280.0, 920.0), // 执行语句
            FROST_PIXEL_BUDGET, // 构造或分支 FROST_PIXEL_BUDGET
        ); // 执行语句
        assert!(width * height <= FROST_PIXEL_BUDGET); // 断言校验结果
        assert!(width >= 1 && height >= 1); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn small_windows_keep_the_existing_minimum_texture_size() { // 定义函数 small_windows_keep_the_existing_minimum_texture_size
        let (width, height) = background_size( // 解构绑定变量
            Vec2::new(320.0, 240.0), // 执行语句
            Vec2::new(0.72, 0.72), // 执行语句
            Vec2::new(360.0, 240.0), // 执行语句
            Vec2::new(1280.0, 920.0), // 执行语句
            FROST_PIXEL_BUDGET, // 构造或分支 FROST_PIXEL_BUDGET
        ); // 执行语句
        assert_eq!((width, height), (360, 240)); // 断言校验结果
    } // 结束代码块
} // 结束代码块
