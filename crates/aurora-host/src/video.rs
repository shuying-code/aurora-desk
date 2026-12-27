use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Weak},
};

use aurora_video::{Encoder, PixelFormat};
use image::RgbaImage;
use parking_lot::Mutex;

use std::time::{Duration, Instant};

use aurora_proto::QualityUpdate;

use crate::capture::CapturedImage;

struct EncoderPixels(CapturedImage);

impl AsRef<[u8]> for EncoderPixels {
    fn as_ref(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

enum WeakPixels {
    Rgba(Weak<RgbaImage>),
    Nv12(Weak<Vec<u8>>),
}

impl WeakPixels {
    fn from_image(image: &CapturedImage) -> Self {
        match image {
            CapturedImage::Rgba(rgba) => Self::Rgba(Arc::downgrade(rgba)),
            CapturedImage::Nv12 { data, .. } => Self::Nv12(Arc::downgrade(data)),
        }
    }

    fn matches(&self, image: &CapturedImage) -> bool {
        match (self, image) {
            (Self::Rgba(prev), CapturedImage::Rgba(curr)) => prev
                .upgrade()
                .is_some_and(|prev| Arc::ptr_eq(&prev, curr)),
            (Self::Nv12(prev), CapturedImage::Nv12 { data, .. }) => prev
                .upgrade()
                .is_some_and(|prev| Arc::ptr_eq(&prev, data)),
            _ => false,
        }
    }
}

type EncodeProfile = (u32, u32, u8, PixelFormat);
type HardwareFrame = (u32, u32, Arc<Vec<u8>>);

pub(crate) struct GpuEncoders {
    ffmpeg: Option<PathBuf>,
    slots: Mutex<HashMap<EncodeProfile, Arc<Mutex<EncoderSlot>>>>,
}

const KEYFRAME_RESET_COOLDOWN: Duration = Duration::from_secs(2);

struct EncoderSlot {
    touched: Instant,
    encoder: Option<Encoder<EncoderPixels>>,
    last: Option<(WeakPixels, HardwareFrame)>,
    retry_at: Option<Instant>,
    last_reset: Option<Instant>,
}

pub(crate) struct EncodedGpuFrame {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) data: Arc<Vec<u8>>,
    pub(crate) fresh: bool,
    pub(crate) is_keyframe: bool,
    pub(crate) in_flight: usize,
}

impl GpuEncoders {
    pub(crate) fn new() -> Self {
        Self {
            ffmpeg: aurora_video::ffmpeg_path(),
            slots: Mutex::default(),
        }
    }

    pub(crate) fn available(&self) -> bool {
        self.ffmpeg.is_some()
    }

    /// 立即释放全部硬件编码器进程与 GPU 会话（如最后一个控制端断开后调用）。
    pub(crate) fn release_all(&self) {
        let count = {
            let mut slots = self.slots.lock();
            let n = slots.len();
            slots.clear();
            n
        };
        if count > 0 {
            tracing::info!(released = count, "released idle hardware encoder slot(s)");
        }
    }

    pub(crate) fn encode(
        &self,
        pixels: CapturedImage,
        quality: u8,
        force_keyframe: bool,
        bypass_cache: bool,
    ) -> anyhow::Result<EncodedGpuFrame> {
        let path = self
            .ffmpeg
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("FFmpeg unavailable"))?;
        let (width, height) = pixels.dimensions();
        let format = pixels.pixel_format();
        let slot = {
            let mut slots = self.slots.lock();
            let key = (width, height, quality, format);
            if !slots.contains_key(&key) {
                // 主动释放闲置的旧分辨率/格式硬件编码器槽位，避免 GPU（如 RX 580）
                // 因并行编码会话数耗尽而退回到慢速 h264_mf 或 JPEG。
                let idle_keys: Vec<EncodeProfile> = slots
                    .iter()
                    .filter(|(k, s)| **k != key && Arc::strong_count(s) == 1)
                    .map(|(k, _)| *k)
                    .collect();
                for idle_key in idle_keys {
                    slots.remove(&idle_key);
                }
            }
            if !slots.contains_key(&key) && slots.len() >= aurora_proto::MAX_ROOM_CLIENTS {
                anyhow::bail!("all hardware encoders are busy");
            }
            slots
                .entry(key)
                .or_insert_with(|| {
                    Arc::new(Mutex::new(EncoderSlot {
                        touched: Instant::now(),
                        encoder: None,
                        last: None,
                        retry_at: None,
                        last_reset: None,
                    }))
                })
                .clone()
        };
        let mut slot = slot.lock();
        slot.touched = Instant::now();
        let mut reset_applied = false;
        if force_keyframe
            && slot.encoder.is_some()
            && slot
                .last_reset
                .is_none_or(|at| at.elapsed() >= KEYFRAME_RESET_COOLDOWN)
        {
            // 长 GOP（P 帧）模式下，关键帧请求触发编码器重置；加 2 秒冷却防止连续重启 FFmpeg 进程。
            slot.encoder = None;
            slot.last = None;
            reset_applied = true;
        }
        if !reset_applied && !bypass_cache {
            if let Some((previous, frame)) = &slot.last {
                if previous.matches(&pixels) {
                    let in_flight = slot.encoder.as_ref().map_or(0, Encoder::in_flight);
                    return Ok(EncodedGpuFrame {
                        width: frame.0,
                        height: frame.1,
                        data: frame.2.clone(),
                        fresh: false,
                        is_keyframe: false,
                        in_flight,
                    });
                }
            }
        }
        if slot.retry_at.is_some_and(|at| Instant::now() < at) {
            anyhow::bail!("hardware encoding unavailable for this resolution");
        }
        let raw = Arc::new(EncoderPixels(pixels.clone()));
        let fresh = slot.encoder.is_none();
        let encoded = if let Some(encoder) = &mut slot.encoder {
            encoder.encode_packet(raw).map(|packet| {
                (
                    encoder.width,
                    encoder.height,
                    Arc::new(packet.data),
                    packet.is_keyframe,
                    encoder.in_flight(),
                )
            })
        } else {
            let cfg = aurora_video::VideoEncoderConfig {
                input_format: format,
                ..aurora_video::VideoEncoderConfig::default()
            };
            Encoder::open_with_config(path, width, height, quality, cfg, raw).map(
                |(encoder, packet)| {
                    let result = (
                        encoder.width,
                        encoder.height,
                        Arc::new(packet.data),
                        packet.is_keyframe,
                        encoder.in_flight(),
                    );
                    slot.encoder = Some(encoder);
                    slot.last_reset = Some(Instant::now());
                    result
                },
            )
        };
        match encoded {
            Ok((w, h, data, is_keyframe, in_flight)) => {
                let frame = (w, h, data);
                slot.last = Some((WeakPixels::from_image(&pixels), frame.clone()));
                Ok(EncodedGpuFrame {
                    width: frame.0,
                    height: frame.1,
                    data: frame.2,
                    fresh,
                    is_keyframe,
                    in_flight,
                })
            }
            Err(error) => {
                slot.encoder = None;
                slot.last = None;
                slot.retry_at = Some(Instant::now() + Duration::from_secs(15));
                Err(error)
            }
        }
    }
}

#[allow(dead_code)]
const PRESSURE_WINDOW: Duration = Duration::from_secs(2);
/// Two congested bandwidth reports within this window confirm that the link
/// itself drains frames slower than the current settings demand.
#[allow(dead_code)]
const BANDWIDTH_WINDOW: Duration = Duration::from_secs(2);
/// Any adaptation step is spaced by this minimum interval so resolution
/// changes cannot cycle faster than hardware encoder startup.
#[allow(dead_code)]
const CHANGE_STEP: Duration = Duration::from_millis(1500);
#[allow(dead_code)]
const RECOVERY_INTERVAL: Duration = Duration::from_secs(5);
/// A resolution recovery must be backed by a sustained run of fast encodes,
/// not a single quiet sample between two expensive frames.
#[allow(dead_code)]
const PRODUCE_FAST_FRAMES: u8 = 8;
#[allow(dead_code)]
const MAX_LEVEL: u8 = 5;
#[allow(dead_code)]
const WIDTH_PERCENT: [u32; 6] = [100, 85, 70, 55, 42, 32];
#[allow(dead_code)]
const QUALITY_STEP: [u8; 6] = [0, 7, 17, 27, 37, 47];
/// Adaptation may temporarily go below the UI's 30 fps minimum. Keeping the
/// floor at 30 makes a 30 fps preference impossible to reduce, so congestion
/// cannot recover at all.
#[allow(dead_code)]
const MIN_ADAPTIVE_FPS: u32 = 15;

#[allow(dead_code)]
pub(crate) struct AdaptiveVideo {
    level: u8,
    last_replaced: Option<Instant>,
    last_slow: Option<Instant>,
    last_congested: Option<Instant>,
    last_change: Instant,
    fast_streak: u8,
}

#[allow(dead_code)]
impl AdaptiveVideo {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            level: 0,
            last_replaced: None,
            last_slow: None,
            last_congested: None,
            last_change: now,
            fast_streak: 0,
        }
    }

    /// Every congestion signal must stay quiet for a full recovery interval
    /// before the stream climbs back toward the preferred settings.
    fn settled(&self, now: Instant) -> bool {
        [self.last_replaced, self.last_slow, self.last_congested]
            .iter()
            .flatten()
            .all(|at| now.duration_since(*at) >= RECOVERY_INTERVAL)
    }

    fn level_down(&mut self, now: Instant) -> bool {
        if self.level >= MAX_LEVEL || now.duration_since(self.last_change) < CHANGE_STEP {
            return false;
        }
        self.level += 1;
        self.last_change = now;
        self.fast_streak = 0;
        true
    }

    /// Consumes every pressure signal from one frame in a single pass. A
    /// downgrade is applied at most once, so simultaneous slow encode and slow
    /// delivery cannot skip a level.
    pub(crate) fn observe_pressure(
        &mut self,
        replaced: bool,
        slow_encode: bool,
        slow_delivery: bool,
        now: Instant,
    ) -> bool {
        let mut changed = false;
        if replaced {
            let previous = self.last_replaced.replace(now);
            if previous.is_some_and(|at| now.duration_since(at) <= PRESSURE_WINDOW) {
                changed |= self.level_down(now);
            }
        }
        if slow_encode {
            // 与 replaced / slow_delivery 一致：要求窗口内连续 2 次慢编码再降档，
            // 避免单帧偶发抖动直接把 4K 硬件编码器推入降档重建风暴。
            let previous = self.last_slow.replace(now);
            if previous.is_some_and(|at| now.duration_since(at) <= PRESSURE_WINDOW) {
                changed |= self.level_down(now);
            }
        }
        if slow_delivery {
            let previous = self.last_congested.replace(now);
            if previous.is_some_and(|at| now.duration_since(at) <= BANDWIDTH_WINDOW) {
                changed |= self.level_down(now);
            }
        }
        if replaced || slow_encode || slow_delivery {
            self.fast_streak = 0;
        }
        changed
    }

    /// A one-off full-frame resync says nothing about steady-state encoder
    /// cost, so it invalidates any partial recovery streak.
    pub(crate) fn note_resync(&mut self) {
        self.fast_streak = 0;
    }

    /// Recovery requires real encode headroom, a sustained fast streak and a
    /// quiet pressure history. It is a single action, never a side effect of a
    /// no-pressure sample in one of the individual signal observers.
    pub(crate) fn recover(&mut self, fast_encode: bool, now: Instant) -> bool {
        if self.level == 0 || !fast_encode {
            self.fast_streak = 0;
            return false;
        }
        self.fast_streak = self.fast_streak.saturating_add(1);
        if self.fast_streak < PRODUCE_FAST_FRAMES
            || now.duration_since(self.last_change) < RECOVERY_INTERVAL
            || !self.settled(now)
        {
            return false;
        }
        self.level -= 1;
        self.last_change = now;
        self.fast_streak = 0;
        true
    }

    pub(crate) fn settings(&self, preferred: &QualityUpdate) -> QualityUpdate {
        let level = usize::from(self.level).min(MAX_LEVEL as usize);
        // The UI still presents one "original quality" preference. Under
        // sustained pressure that preference must yield resolution and JPEG
        // quality too: lowering only fps leaves every 4K keyframe expensive,
        // so the encoder stays saturated and the controller sees single-digit
        // fps. These levels recover to the exact preferred values.
        let width = preferred.max_width * WIDTH_PERCENT[level] / 100;
        let quality = preferred
            .quality
            .saturating_sub(QUALITY_STEP[level])
            .max(24);
        let fps = u32::from(preferred.target_fps) * (100 - u32::from(self.level) * 10) / 100;
        QualityUpdate {
            quality,
            max_width: width.max(preferred.max_width.min(480)),
            target_fps: fps.max(MIN_ADAPTIVE_FPS) as u8,
            monitor_id: preferred.monitor_id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_pressure_reduces_video_and_recovery_is_gradual() {
        let start = Instant::now();
        let mut video = AdaptiveVideo::new(start);
        let preferred = QualityUpdate {
            quality: 92,
            max_width: 3840,
            target_fps: 60,
            monitor_id: Some(2),
        };
        assert!(!video.observe_pressure(true, false, false, start + Duration::from_secs(2)));
        assert!(video.observe_pressure(true, false, false, start + Duration::from_millis(2100)));
        let reduced = video.settings(&preferred);
        assert!(reduced.max_width < preferred.max_width);
        assert!(reduced.quality < preferred.quality);
        assert!(reduced.target_fps < preferred.target_fps);
        assert_eq!(reduced.monitor_id, preferred.monitor_id);
        assert!(!video.observe_pressure(false, false, false, start + Duration::from_millis(6500)));
        let mut now = start + Duration::from_secs(8);
        let mut recovered = false;
        for _ in 0..PRODUCE_FAST_FRAMES {
            recovered |= video.recover(true, now);
            now += Duration::from_millis(20);
        }
        assert!(recovered);
        assert_eq!(video.settings(&preferred), preferred);
    }

    #[test]
    fn repeated_slow_produce_ticks_reduce_video_and_sustained_fast_produce_recovers() {
        let start = Instant::now();
        let mut video = AdaptiveVideo::new(start);
        let preferred = QualityUpdate {
            quality: 92,
            max_width: 3840,
            target_fps: 60,
            monitor_id: Some(2),
        };
        // 单次慢帧抖动不误降档，窗口内第 2 次确认才降档。
        assert!(!video.observe_pressure(false, true, false, start + Duration::from_secs(2)));
        assert!(video.observe_pressure(false, true, false, start + Duration::from_millis(2500)));
        let reduced = video.settings(&preferred);
        assert!(reduced.max_width < preferred.max_width);
        assert!(reduced.quality < preferred.quality);
        assert!(reduced.target_fps < preferred.target_fps);
        let mut now = start + Duration::from_secs(8);
        for _ in 1..PRODUCE_FAST_FRAMES {
            assert!(!video.recover(true, now));
            now += Duration::from_millis(20);
        }
        assert!(video.recover(true, now));
        assert_eq!(video.settings(&preferred), preferred);
    }

    #[test]
    fn produce_recovery_requires_encode_headroom() {
        let start = Instant::now();
        let mut video = AdaptiveVideo::new(start);
        let preferred = QualityUpdate::default();
        assert!(!video.observe_pressure(false, true, false, start + Duration::from_secs(2)));
        assert!(video.observe_pressure(false, true, false, start + Duration::from_millis(2500)));
        let reduced = video.settings(&preferred);
        assert!(reduced.max_width < preferred.max_width);
        assert!(!video.observe_pressure(false, false, false, start + Duration::from_secs(9)));
        assert!(!video.recover(false, start + Duration::from_secs(9)));
        assert_eq!(video.settings(&preferred).max_width, reduced.max_width);
        let mut now = start + Duration::from_secs(10);
        for _ in 1..PRODUCE_FAST_FRAMES {
            assert!(!video.recover(true, now));
            now += Duration::from_millis(20);
        }
        assert!(video.recover(true, now));
        assert_eq!(video.settings(&preferred), preferred);
    }

    #[test]
    fn resync_frames_break_the_fast_recovery_streak() {
        let start = Instant::now();
        let mut video = AdaptiveVideo::new(start);
        let preferred = QualityUpdate::default();
        assert!(!video.observe_pressure(false, true, false, start + Duration::from_secs(2)));
        assert!(video.observe_pressure(false, true, false, start + Duration::from_millis(2500)));
        let reduced = video.settings(&preferred);
        assert!(reduced.max_width < preferred.max_width);

        let mut now = start + Duration::from_secs(9);
        for _ in 1..PRODUCE_FAST_FRAMES {
            assert!(!video.recover(true, now));
            now += Duration::from_millis(20);
        }
        // The resized keyframe is not evidence of steady-state headroom.
        video.note_resync();
        for _ in 1..PRODUCE_FAST_FRAMES {
            assert!(!video.recover(true, now));
            now += Duration::from_millis(20);
        }
        assert!(video.recover(true, now));
        assert_eq!(video.settings(&preferred), preferred);
    }

    #[test]
    fn sustained_low_bandwidth_reduces_video_and_recovers() {
        let start = Instant::now();
        let mut video = AdaptiveVideo::new(start);
        let preferred = QualityUpdate {
            quality: 92,
            max_width: 3840,
            target_fps: 60,
            monitor_id: Some(2),
        };
        assert!(!video.observe_pressure(false, false, true, start + Duration::from_secs(1)));
        assert!(video.observe_pressure(false, false, true, start + Duration::from_millis(1500)));
        let reduced = video.settings(&preferred);
        assert!(reduced.max_width < preferred.max_width);
        assert!(reduced.quality < preferred.quality);
        assert!(reduced.target_fps < preferred.target_fps);
        let mut now = start + Duration::from_secs(7);
        let mut recovered = false;
        for _ in 0..PRODUCE_FAST_FRAMES {
            recovered |= video.recover(true, now);
            now += Duration::from_millis(20);
        }
        assert!(recovered);
        assert_eq!(video.settings(&preferred), preferred);
    }

    #[test]
    fn recovery_waits_for_every_congestion_signal() {
        let start = Instant::now();
        let mut video = AdaptiveVideo::new(start);
        assert!(!video.observe_pressure(false, false, true, start + Duration::from_secs(1)));
        assert!(video.observe_pressure(false, false, true, start + Duration::from_millis(1500)));
        assert!(!video.observe_pressure(true, false, false, start + Duration::from_secs(3)));
        // Bandwidth cleared, but the recent writer pressure holds the level.
        let mut now = start + Duration::from_secs(7);
        let mut recovered = false;
        for _ in 0..PRODUCE_FAST_FRAMES {
            recovered |= video.recover(true, now);
            now += Duration::from_millis(20);
        }
        assert!(!recovered);
        assert_eq!(video.settings(&QualityUpdate::default()).max_width, 6528);
        let mut recovered = false;
        now = start + Duration::from_secs(9);
        for _ in 0..PRODUCE_FAST_FRAMES {
            recovered |= video.recover(true, now);
            now += Duration::from_millis(20);
        }
        assert!(recovered);
        assert_eq!(
            video.settings(&QualityUpdate::default()),
            QualityUpdate::default()
        );
    }

    #[test]
    fn non_original_preference_still_adapts_resolution_and_quality() {
        let start = Instant::now();
        let mut video = AdaptiveVideo::new(start);
        let preferred = QualityUpdate {
            quality: 80,
            max_width: 1920,
            target_fps: 60,
            monitor_id: None,
        };
        assert!(!video.observe_pressure(true, false, false, start + Duration::from_secs(2)));
        assert!(video.observe_pressure(true, false, false, start + Duration::from_millis(2100)));
        let reduced = video.settings(&preferred);
        assert!(reduced.max_width < preferred.max_width);
        assert!(reduced.quality < preferred.quality);
        assert!(reduced.target_fps < preferred.target_fps);
    }

    #[test]
    fn thirty_fps_preference_can_reduce_below_the_ui_minimum() {
        let start = Instant::now();
        let mut video = AdaptiveVideo::new(start);
        let preferred = QualityUpdate {
            quality: 92,
            max_width: 3840,
            target_fps: 30,
            monitor_id: None,
        };
        assert!(!video.observe_pressure(false, false, true, start + Duration::from_secs(1)));
        assert!(video.observe_pressure(false, false, true, start + Duration::from_millis(1500)));
        let reduced = video.settings(&preferred);
        assert!(reduced.target_fps < preferred.target_fps);
        assert!(reduced.target_fps >= MIN_ADAPTIVE_FPS as u8);
    }

    #[test]
    fn repeated_produce_pressure_can_reach_a_low_latency_4k_delivery_size() {
        let start = Instant::now();
        let mut video = AdaptiveVideo::new(start);
        let preferred = QualityUpdate {
            quality: 92,
            max_width: 3840,
            target_fps: 30,
            monitor_id: None,
        };
        // 初始预热需要至少 1 次确认 + 间隔 CHANGE_STEP(1.5s) 后逐级降档。
        let mut t = start + Duration::from_millis(1600);
        assert!(!video.observe_pressure(false, true, false, t));
        for _ in 0..MAX_LEVEL {
            t += Duration::from_millis(1600);
            assert!(video.observe_pressure(false, true, false, t));
        }
        let reduced = video.settings(&preferred);
        assert_eq!(reduced.max_width, 1228);
        assert_eq!(reduced.quality, 45);
        assert_eq!(reduced.target_fps, MIN_ADAPTIVE_FPS as u8);
    }

    #[test]
    fn release_all_clears_idle_encoder_slots() {
        let encoders = GpuEncoders::new();
        encoders.slots.lock().insert(
            (1920, 1080, 95, PixelFormat::Nv12),
            Arc::new(Mutex::new(EncoderSlot {
                touched: Instant::now(),
                encoder: None,
                last: None,
                retry_at: None,
                last_reset: None,
            })),
        );
        assert_eq!(encoders.slots.lock().len(), 1);
        encoders.release_all();
        assert!(encoders.slots.lock().is_empty());
    }
}
