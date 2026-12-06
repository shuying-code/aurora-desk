use std::time::{Duration, Instant};

use egui::{Color32, ColorImage, Context, Rect, TextureHandle, TextureOptions, Vec2};

use crate::settings::UiMaterial;
use crate::theme;

const FROST_PIXEL_BUDGET: usize = 400_000;
const STAR_PIXEL_BUDGET: usize = 320_000;
const RESIZE_DEBOUNCE: Duration = Duration::from_millis(120);

pub struct StarMistBackground {
    texture: Option<TextureHandle>,
    size: Vec2,
    observed_size: Vec2,
    dirty_since: Option<Instant>,
}

impl Default for StarMistBackground {
    fn default() -> Self {
        Self {
            texture: None,
            size: Vec2::ZERO,
            observed_size: Vec2::ZERO,
            dirty_since: None,
        }
    }
}

pub struct FrostGlassBackground {
    texture: Option<TextureHandle>,
    size: Vec2,
    observed_size: Vec2,
    dirty_since: Option<Instant>,
}

impl Default for FrostGlassBackground {
    fn default() -> Self {
        Self {
            texture: None,
            size: Vec2::ZERO,
            observed_size: Vec2::ZERO,
            dirty_since: None,
        }
    }
}

impl FrostGlassBackground {
    pub fn paint(&mut self, ctx: &Context, material: UiMaterial) {
        let screen = ctx.screen_rect();
        if screen.width() < 2.0 || screen.height() < 2.0 {
            return;
        }
        if material == UiMaterial::Solid {
            ctx.layer_painter(egui::LayerId::background()).rect_filled(
                screen,
                0.0,
                theme::FROST_GLASS_TOKENS.space_deep,
            );
            return;
        }
        let now = Instant::now();
        if (self.observed_size - screen.size()).length() > 2.0 {
            self.observed_size = screen.size();
            self.dirty_since = Some(now);
        }
        let resized = (self.size - screen.size()).length() > 2.0;
        let settled = self
            .dirty_since
            .map(|since| now.duration_since(since) >= RESIZE_DEBOUNCE)
            .unwrap_or(true);
        if self.texture.is_none() || (resized && settled) {
            let image = make_frost_glass(screen.size());
            self.texture =
                Some(ctx.load_texture("frost-glass-background", image, TextureOptions::LINEAR));
            self.size = screen.size();
            self.observed_size = screen.size();
            self.dirty_since = None;
        }
        if let Some(texture) = &self.texture {
            let tint = match material {
                UiMaterial::Mica => Color32::from_white_alpha(180),
                _ => Color32::WHITE,
            };
            ctx.layer_painter(egui::LayerId::background()).image(
                texture.id(),
                screen,
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                tint,
            );
        }
    }
}

impl StarMistBackground {
    pub fn paint(&mut self, ctx: &Context, material: UiMaterial) {
        let screen = ctx.screen_rect();
        if screen.width() < 2.0 || screen.height() < 2.0 {
            return;
        }
        if material == UiMaterial::Solid {
            ctx.layer_painter(egui::LayerId::background()).rect_filled(
                screen,
                0.0,
                theme::SPACE_DEEP,
            );
            return;
        }
        let now = Instant::now();
        if (self.observed_size - screen.size()).length() > 2.0 {
            self.observed_size = screen.size();
            self.dirty_since = Some(now);
        }
        let resized = (self.size - screen.size()).length() > 2.0;
        let settled = self
            .dirty_since
            .map(|since| now.duration_since(since) >= RESIZE_DEBOUNCE)
            .unwrap_or(true);
        if self.texture.is_none() || (resized && settled) {
            let image = make_star_mist(screen.size());
            self.texture =
                Some(ctx.load_texture("star-mist-background", image, TextureOptions::LINEAR));
            self.size = screen.size();
            self.observed_size = screen.size();
            self.dirty_since = None;
        }
        if let Some(texture) = &self.texture {
            let tint = match material {
                UiMaterial::StarMist => Color32::WHITE,
                UiMaterial::Mica => Color32::from_white_alpha(142),
                UiMaterial::Solid => Color32::WHITE,
            };
            ctx.layer_painter(egui::LayerId::background()).image(
                texture.id(),
                screen,
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                tint,
            );
        }
    }
}

fn make_frost_glass(size: Vec2) -> ColorImage {
    let (width, height) = background_size(
        size,
        Vec2::new(0.72, 0.72),
        Vec2::new(360.0, 240.0),
        Vec2::new(1280.0, 920.0),
        FROST_PIXEL_BUDGET,
    );
    let mut pixels = vec![0_u8; width * height * 4];
    let mut rng = Lcg::new(0xF205_7A11_2026);

    for y in 0..height {
        for x in 0..width {
            let nx = x as f32 / width.max(1) as f32;
            let ny = y as f32 / height.max(1) as f32;
            let base = frost_base_color(nx, ny);
            let mut r = base[0];
            let mut g = base[1];
            let mut b = base[2];

            // Daylight key light: a broad white bloom from the upper left,
            // a cool graphite rim on the right, and one soft diagonal sheen.
            let key = ((nx - 0.08) / 0.46).powi(2) + ((ny + 0.04) / 0.56).powi(2);
            let key = (-key * 2.2).exp();
            r += 17.0 * key;
            g += 18.0 * key;
            b += 19.0 * key;

            let rim = ((nx - 0.94) / 0.34).powi(2) + ((ny - 0.82) / 0.44).powi(2);
            let rim = (-rim * 2.7).exp();
            r -= 5.0 * rim;
            g -= 4.0 * rim;
            b -= 2.0 * rim;

            let sweep = nx * 0.78 + ny * 0.62 - 1.06;
            let sweep = (-(sweep * sweep) * 150.0).exp();
            r += 6.0 * sweep;
            g += 6.0 * sweep;
            b += 7.0 * sweep;

            // The grid is a hairline drafting layer, visible only on large
            // calm surfaces. It is a subtraction, not a neon overlay.
            let cell = 28_usize;
            let minor = (x % cell == 0) as u8 + (y % cell == 0) as u8;
            let major = (x % (cell * 4) == 0) as u8 + (y % (cell * 4) == 0) as u8;
            let grid = minor as f32 * 0.55 + major as f32 * 0.55;
            r -= grid * 0.65;
            g -= grid * 0.72;
            b -= grid * 0.8;

            // 1-in-4 scanline grain; no animation so remote sessions remain
            // frame-rate friendly.
            if y % 4 == 0 {
                r -= 0.18;
                g -= 0.22;
                b -= 0.26;
            }

            let dx = (nx - 0.5) * 1.45;
            let dy = (ny - 0.5) * 1.18;
            let vignette = (1.0 - (dx * dx + dy * dy) * 0.035).clamp(0.92, 1.0);
            r *= vignette;
            g *= vignette;
            b *= vignette;

            let noise = (rng.next() * 3.2 - 1.6) as i16;
            let index = (y * width + x) * 4;
            pixels[index] = (r as i16 + noise).clamp(0, 255) as u8;
            pixels[index + 1] = (g as i16 + noise).clamp(0, 255) as u8;
            pixels[index + 2] = (b as i16 + noise).clamp(0, 255) as u8;
            pixels[index + 3] = 242;
        }
    }

    // Sparse grey signal ticks, like registration marks on a product sheet.
    for _ in 0..42 {
        let x = (rng.next() * (width.saturating_sub(24)) as f32) as usize;
        let y = (rng.next() * height as f32) as usize;
        let len = 4 + (rng.next() * 10.0) as usize;
        let depth = 4 + (rng.next() * 8.0) as u8;
        for offset in 0..len {
            let index = (y * width + x + offset) * 4;
            if index + 3 < pixels.len() {
                pixels[index] = pixels[index].saturating_sub(depth);
                pixels[index + 1] = pixels[index + 1].saturating_sub(depth);
                pixels[index + 2] = pixels[index + 2].saturating_sub(depth);
            }
        }
    }

    ColorImage::from_rgba_unmultiplied([width, height], &pixels)
}

fn frost_base_color(x: f32, y: f32) -> [f32; 3] {
    let top = [252.0, 253.0, 254.0];
    let bottom = [240.0, 242.0, 246.0];
    let t = (x * 0.22 + y * 0.78).clamp(0.0, 1.0);
    [
        top[0] + (bottom[0] - top[0]) * t,
        top[1] + (bottom[1] - top[1]) * t,
        top[2] + (bottom[2] - top[2]) * t,
    ]
}

fn make_star_mist(size: Vec2) -> ColorImage {
    let (width, height) = background_size(
        size,
        Vec2::new(0.62, 0.62),
        Vec2::new(320.0, 220.0),
        Vec2::new(1100.0, 820.0),
        STAR_PIXEL_BUDGET,
    );
    let mut pixels = vec![0_u8; width * height * 4];
    let mut rng = Lcg::new(0x51A7_2026_C0DE);

    for y in 0..height {
        for x in 0..width {
            let nx = x as f32 / width.max(1) as f32;
            let ny = y as f32 / height.max(1) as f32;
            let base = base_color(nx, ny);
            let mut r = base[0];
            let mut g = base[1];
            let mut b = base[2];

            for blob in BLOBS {
                let dx = (nx - blob.x) / blob.rx;
                let dy = (ny - blob.y) / blob.ry;
                let strength = (-(dx * dx + dy * dy) * 2.65).exp();
                r += blob.color[0] as f32 * strength * blob.intensity;
                g += blob.color[1] as f32 * strength * blob.intensity;
                b += blob.color[2] as f32 * strength * blob.intensity;
            }

            let dx = (nx - 0.5) * 1.55;
            let dy = (ny - 0.5) * 1.22;
            let vignette = (1.0 - (dx * dx + dy * dy) * 0.38).clamp(0.56, 1.0);
            r *= vignette;
            g *= vignette;
            b *= vignette;

            let index = (y * width + x) * 4;
            pixels[index] = r.clamp(0.0, 255.0) as u8;
            pixels[index + 1] = g.clamp(0.0, 255.0) as u8;
            pixels[index + 2] = b.clamp(0.0, 255.0) as u8;
            pixels[index + 3] = 255;
        }
    }

    let star_count = ((width * height) / 5400).clamp(70, 150);
    for _ in 0..star_count {
        let x = (rng.next() * width as f32) as usize;
        let y = (rng.next() * height as f32) as usize;
        let brightness = 0.35 + rng.next() * 0.65;
        let warm = rng.next();
        let color = if warm < 0.10 {
            [132.0, 240.0, 220.0]
        } else if warm < 0.28 {
            [184.0, 194.0, 255.0]
        } else {
            [225.0, 244.0, 255.0]
        };
        add_star(&mut pixels, width, height, x, y, color, brightness);
    }

    for y in 0..height {
        for x in 0..width {
            let noise = (rng.next() * 6.0 - 3.0) as i16;
            let index = (y * width + x) * 4;
            for channel in 0..3 {
                pixels[index + channel] =
                    (pixels[index + channel] as i16 + noise).clamp(0, 255) as u8;
            }
        }
    }

    ColorImage::from_rgba_unmultiplied([width, height], &pixels)
}

fn background_size(
    screen: Vec2,
    scale: Vec2,
    minimum: Vec2,
    maximum: Vec2,
    pixel_budget: usize,
) -> (usize, usize) {
    let width = (screen.x * scale.x).clamp(minimum.x, maximum.x);
    let height = (screen.y * scale.y).clamp(minimum.y, maximum.y);
    let pixels = width * height;
    let (width, height) = if pixels > pixel_budget as f32 {
        let factor = (pixel_budget as f32 / pixels).sqrt();
        (width * factor, height * factor)
    } else {
        (width, height)
    };
    (
        (width.floor() as usize).max(1),
        (height.floor() as usize).max(1),
    )
}

fn base_color(x: f32, y: f32) -> [f32; 3] {
    let top = [7.0, 11.0, 19.0];
    let bottom = [4.0, 7.0, 13.0];
    let t = (x * 0.14 + y * 0.86).clamp(0.0, 1.0);
    [
        top[0] + (bottom[0] - top[0]) * t,
        top[1] + (bottom[1] - top[1]) * t,
        top[2] + (bottom[2] - top[2]) * t,
    ]
}

fn add_star(
    pixels: &mut [u8],
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    color: [f32; 3],
    brightness: f32,
) {
    for dy in -1_i32..=1 {
        for dx in -1_i32..=1 {
            let px = x as i32 + dx;
            let py = y as i32 + dy;
            if px < 0 || py < 0 || px >= width as i32 || py >= height as i32 {
                continue;
            }
            let falloff = if dx == 0 && dy == 0 { 1.0 } else { 0.24 };
            let index = (py as usize * width + px as usize) * 4;
            for channel in 0..3 {
                pixels[index + channel] = (pixels[index + channel] as f32
                    + color[channel] * brightness * falloff)
                    .clamp(0.0, 255.0) as u8;
            }
        }
    }
}

struct Blob {
    x: f32,
    y: f32,
    rx: f32,
    ry: f32,
    color: [u8; 3],
    intensity: f32,
}

const BLOBS: [Blob; 3] = [
    Blob {
        x: 0.03,
        y: -0.08,
        rx: 0.37,
        ry: 0.52,
        color: [58, 176, 255],
        intensity: 0.30,
    },
    Blob {
        x: 0.98,
        y: -0.04,
        rx: 0.34,
        ry: 0.48,
        color: [136, 84, 255],
        intensity: 0.28,
    },
    Blob {
        x: 0.52,
        y: 1.08,
        rx: 0.46,
        ry: 0.34,
        color: [32, 216, 178],
        intensity: 0.14,
    },
];

struct Lcg(u64);

impl Lcg {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((self.0 >> 33) as f32) / (((1_u64 << 31) - 1) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_texture_stays_within_pixel_budget() {
        let (width, height) = background_size(
            Vec2::new(3840.0, 2160.0),
            Vec2::new(0.72, 0.72),
            Vec2::new(360.0, 240.0),
            Vec2::new(1280.0, 920.0),
            FROST_PIXEL_BUDGET,
        );
        assert!(width * height <= FROST_PIXEL_BUDGET);
        assert!(width >= 1 && height >= 1);
    }

    #[test]
    fn small_windows_keep_the_existing_minimum_texture_size() {
        let (width, height) = background_size(
            Vec2::new(320.0, 240.0),
            Vec2::new(0.72, 0.72),
            Vec2::new(360.0, 240.0),
            Vec2::new(1280.0, 920.0),
            FROST_PIXEL_BUDGET,
        );
        assert_eq!((width, height), (360, 240));
    }
}
