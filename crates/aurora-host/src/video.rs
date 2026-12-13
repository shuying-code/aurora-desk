use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Weak},
};

use aurora_video::Encoder;
use image::RgbaImage;
use parking_lot::Mutex;

use std::time::{Duration, Instant};

use aurora_proto::QualityUpdate;

struct EncoderPixels(Arc<RgbaImage>);

impl AsRef<[u8]> for EncoderPixels {
    fn as_ref(&self) -> &[u8] {
        self.0.as_raw()
    }
}

type EncodeProfile = (u32, u32, u8);
type HardwareFrame = (u32, u32, Arc<Vec<u8>>);

pub(crate) struct GpuEncoders {
    ffmpeg: Option<PathBuf>,
    slots: Mutex<HashMap<EncodeProfile, Arc<Mutex<EncoderSlot>>>>,
}

struct EncoderSlot {
    touched: Instant,
    encoder: Option<Encoder<EncoderPixels>>,
    last: Option<(Weak<RgbaImage>, HardwareFrame)>,
    retry_at: Option<Instant>,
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

    pub(crate) fn encode(
        &self,
        pixels: Arc<RgbaImage>,
        quality: u8,
    ) -> anyhow::Result<(u32, u32, Arc<Vec<u8>>, bool)> {
        let path = self
            .ffmpeg
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("FFmpeg unavailable"))?;
        let (width, height) = pixels.dimensions();
        // Quantize quality to avoid reopening an encoder for minor slider or
        // adaptation changes. Sessions with the same output use one GPU stream.
        let quality = quality / 8 * 8;
        let slot = {
            let mut slots = self.slots.lock();
            let key = (width, height, quality);
            if !slots.contains_key(&key) && slots.len() >= aurora_proto::MAX_ROOM_CLIENTS {
                let oldest = slots
                    .iter()
                    .filter(|(_, slot)| Arc::strong_count(slot) == 1)
                    .map(|(key, slot)| (*key, slot.lock().touched))
                    .min_by_key(|(_, touched)| *touched)
                    .map(|(key, _)| key);
                if let Some(key) = oldest {
                    slots.remove(&key);
                } else {
                    anyhow::bail!("all hardware encoders are busy");
                }
            }
            slots
                .entry(key)
                .or_insert_with(|| {
                    Arc::new(Mutex::new(EncoderSlot {
                        touched: Instant::now(),
                        encoder: None,
                        last: None,
                        retry_at: None,
                    }))
                })
                .clone()
        };
        let mut slot = slot.lock();
        slot.touched = Instant::now();
        if let Some((previous, frame)) = &slot.last {
            if previous
                .upgrade()
                .is_some_and(|previous| Arc::ptr_eq(&previous, &pixels))
            {
                return Ok((frame.0, frame.1, frame.2.clone(), false));
            }
        }
        if slot.retry_at.is_some_and(|at| Instant::now() < at) {
            anyhow::bail!("hardware encoding unavailable for this resolution");
        }
        let raw = Arc::new(EncoderPixels(pixels.clone()));
        let fresh = slot.encoder.is_none();
        let encoded = if let Some(encoder) = &mut slot.encoder {
            encoder
                .encode(raw)
                .map(|data| (encoder.width, encoder.height, Arc::new(data)))
        } else {
            Encoder::open(path, width, height, quality, raw).map(|(encoder, data)| {
                let result = (encoder.width, encoder.height, Arc::new(data));
                slot.encoder = Some(encoder);
                result
            })
        };
        match encoded {
            Ok(frame) => {
                slot.last = Some((Arc::downgrade(&pixels), frame.clone()));
                Ok((frame.0, frame.1, frame.2, fresh))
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

const PRESSURE_WINDOW: Duration = Duration::from_secs(1);
/// Two slow capture/encode ticks reported within this window trigger one
/// quality step down.
const PRODUCE_WINDOW: Duration = Duration::from_secs(2);
/// Two congested bandwidth reports within this window confirm that the link
/// itself drains frames slower than the current settings demand.
const BANDWIDTH_WINDOW: Duration = Duration::from_secs(2);
/// Any adaptation step is spaced by this minimum interval so the send-pressure
/// produce-pressure and bandwidth paths cannot double-escalate at the same
/// moment.
const CHANGE_STEP: Duration = Duration::from_millis(500);
const RECOVERY_INTERVAL: Duration = Duration::from_secs(5);
const MAX_LEVEL: u8 = 3;
/// Adaptation may temporarily go below the UI's 30 fps minimum. Keeping the
/// floor at 30 makes a 30 fps preference impossible to reduce, so congestion
/// cannot recover at all.
const MIN_ADAPTIVE_FPS: u32 = 15;

pub(crate) struct AdaptiveVideo {
    level: u8,
    last_replaced: Option<Instant>,
    last_slow: Option<Instant>,
    last_congested: Option<Instant>,
    last_change: Instant,
}

impl AdaptiveVideo {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            level: 0,
            last_replaced: None,
            last_slow: None,
            last_congested: None,
            last_change: now,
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

    /// Two replacements close together indicate that the writer cannot keep
    /// up. Recover one step at a time after sustained headroom.
    pub(crate) fn observe(&mut self, replaced: bool, now: Instant) -> bool {
        if replaced {
            let previous = self.last_replaced.replace(now);
            if self.level < MAX_LEVEL
                && now.duration_since(self.last_change) >= CHANGE_STEP
                && previous.is_some_and(|at| now.duration_since(at) <= PRESSURE_WINDOW)
            {
                self.level += 1;
                self.last_change = now;
                return true;
            }
        } else if self.level > 0
            && now.duration_since(self.last_change) >= RECOVERY_INTERVAL
            && self.settled(now)
        {
            self.level -= 1;
            self.last_change = now;
            return true;
        }
        false
    }

    /// Two slow produce ticks close together indicate that capture and/or
    /// JPEG encoding cannot keep up with the target frame rate. Recovery is
    /// shared with [`Self::observe`]: sustained headroom on every signal.
    pub(crate) fn observe_produce(&mut self, slow: bool, now: Instant) -> bool {
        if slow {
            let previous = self.last_slow.replace(now);
            if self.level < MAX_LEVEL
                && now.duration_since(self.last_change) >= CHANGE_STEP
                && previous.is_some_and(|at| now.duration_since(at) <= PRODUCE_WINDOW)
            {
                self.level += 1;
                self.last_change = now;
                return true;
            }
        } else if self.level > 0
            && now.duration_since(self.last_change) >= RECOVERY_INTERVAL
            && self.settled(now)
        {
            self.level -= 1;
            self.last_change = now;
            return true;
        }
        false
    }

    /// Two congested meter reports close together indicate that the effective
    /// outbound throughput cannot sustain the current settings. Recovery is
    /// shared with every other congestion signal via [`Self::settled`].
    pub(crate) fn observe_bandwidth(&mut self, congested: bool, now: Instant) -> bool {
        if congested {
            let previous = self.last_congested.replace(now);
            if self.level < MAX_LEVEL
                && now.duration_since(self.last_change) >= CHANGE_STEP
                && previous.is_some_and(|at| now.duration_since(at) <= BANDWIDTH_WINDOW)
            {
                self.level += 1;
                self.last_change = now;
                return true;
            }
        } else if self.level > 0
            && now.duration_since(self.last_change) >= RECOVERY_INTERVAL
            && self.settled(now)
        {
            self.level -= 1;
            self.last_change = now;
            return true;
        }
        false
    }

    pub(crate) fn settings(&self, preferred: &QualityUpdate) -> QualityUpdate {
        let level = u32::from(self.level);
        // 原画模式（4K/92）只通过降低帧率泄压：改分辨率或画质会迫使硬件
        // 编码器重开并在控制端触发整帧重同步，视觉上就是画面反复跳变。
        let original = preferred.quality >= 90 && preferred.max_width >= 3840;
        let width = if original {
            preferred.max_width
        } else {
            preferred.max_width * (100 - level * 15) / 100
        };
        let quality = if original {
            preferred.quality
        } else {
            preferred.quality.saturating_sub(self.level * 10).max(20)
        };
        let fps = u32::from(preferred.target_fps) * (100 - level * 20) / 100;
        QualityUpdate {
            quality,
            max_width: width.max(preferred.max_width.min(480)),
            target_fps: fps.max(MIN_ADAPTIVE_FPS) as u8,
            monitor_id: preferred.monitor_id,
        }
    }
}

/// A stream demanding less than this stays untouched: tiny partial patches
/// fit any link, so adapting for a momentary dip would only waste quality.
const MIN_DEMAND_BPS: f64 = 64.0 * 1024.0;
/// The observed throughput average folds over windows of this duration.
const RATE_WINDOW: Duration = Duration::from_secs(1);
/// Draining below this share of the current demand declares low bandwidth.
const RATE_SET_RATIO: f64 = 0.85;
/// Once flagged, the estimate must reach this share of demand to clear, so
/// borderline links neither flap nor wedge at a single level.
const RATE_CLEAR_RATIO: f64 = 1.05;
/// The first folded windows only warm up the average; no verdict is emitted.
const RATE_WARMUP_FOLDS: u32 = 2;
/// Mixing factor shared by the frame-size and throughput moving averages.
const RATE_ALPHA: f64 = 0.3;

/// Estimates how fast delivered frame bytes actually drain versus the
/// throughput the current settings demand, without assuming anything about
/// the codec. Full frames and tiny partial patches feed the same averages,
/// so the demand shrinks in step with the traffic the stream really carries.
pub(crate) struct BandwidthMeter {
    window_start: Option<Instant>,
    window_bytes: u64,
    folds: u32,
    ema_rate: Option<f64>,
    ema_frame: f64,
    congested: bool,
}

impl BandwidthMeter {
    pub(crate) fn new() -> Self {
        Self {
            window_start: None,
            window_bytes: 0,
            folds: 0,
            ema_rate: None,
            ema_frame: 0.0,
            congested: false,
        }
    }

    /// Feeds one delivered frame into the meter and re-evaluates congestion.
    /// `frames_per_second` is the effective target after adaptation, so the
    /// demand measurement tracks the settings it is compared against.
    pub(crate) fn congested(
        &mut self,
        frame_bytes: u64,
        frames_per_second: u32,
        now: Instant,
    ) -> bool {
        let bytes = frame_bytes as f64;
        self.ema_frame = if self.ema_frame == 0.0 {
            bytes
        } else {
            self.ema_frame * (1.0 - RATE_ALPHA) + bytes * RATE_ALPHA
        };
        let Some(start) = self.window_start else {
            self.window_start = Some(now);
            self.window_bytes = frame_bytes;
            return false;
        };
        self.window_bytes = self.window_bytes.saturating_add(frame_bytes);
        let elapsed = now.saturating_duration_since(start);
        if elapsed >= RATE_WINDOW {
            let rate = self.window_bytes as f64 / elapsed.as_secs_f64().max(0.001);
            self.ema_rate = Some(match self.ema_rate {
                None => rate,
                Some(previous) => previous * (1.0 - RATE_ALPHA) + rate * RATE_ALPHA,
            });
            self.folds = self.folds.saturating_add(1);
            self.window_start = Some(now);
            self.window_bytes = 0;
            let demand = self.ema_frame * f64::from(frames_per_second.max(1));
            if self.folds < RATE_WARMUP_FOLDS || demand <= MIN_DEMAND_BPS {
                self.congested = false;
            } else if self.congested {
                self.congested = self
                    .ema_rate
                    .is_some_and(|rate| rate < demand * RATE_CLEAR_RATIO);
            } else {
                self.congested = self
                    .ema_rate
                    .is_some_and(|rate| rate < demand * RATE_SET_RATIO);
            }
        }
        self.congested
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_window(
        meter: &mut BandwidthMeter,
        start: Instant,
        spacing: Duration,
        samples: usize,
        bytes: u64,
        frames_per_second: u32,
    ) {
        let mut now = start;
        for _ in 0..samples {
            meter.congested(bytes, frames_per_second, now);
            now += spacing;
        }
    }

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
        assert!(!video.observe(true, start + Duration::from_secs(1)));
        assert!(video.observe(true, start + Duration::from_millis(1100)));
        let reduced = video.settings(&preferred);
        // 原画模式只降帧率：分辨率与画质保持不变，避免重开编码器与整帧重同步。
        assert_eq!(reduced.max_width, preferred.max_width);
        assert_eq!(reduced.quality, preferred.quality);
        assert!(reduced.target_fps < preferred.target_fps);
        assert_eq!(reduced.monitor_id, preferred.monitor_id);
        assert!(!video.observe(false, start + Duration::from_millis(5500)));
        assert!(video.observe(false, start + Duration::from_millis(7000)));
        assert_eq!(video.settings(&preferred), preferred);
    }

    #[test]
    fn sustained_slow_produce_reduces_video_and_fast_produce_recovers() {
        let start = Instant::now();
        let mut video = AdaptiveVideo::new(start);
        let preferred = QualityUpdate {
            quality: 92,
            max_width: 3840,
            target_fps: 60,
            monitor_id: Some(2),
        };
        assert!(!video.observe_produce(true, start + Duration::from_secs(1)));
        assert!(video.observe_produce(true, start + Duration::from_millis(1500)));
        let reduced = video.settings(&preferred);
        // 原画模式只降帧率：分辨率与画质保持不变，避免重开编码器与整帧重同步。
        assert_eq!(reduced.max_width, preferred.max_width);
        assert_eq!(reduced.quality, preferred.quality);
        assert!(reduced.target_fps < preferred.target_fps);
        assert!(video.observe_produce(false, start + Duration::from_millis(7000)));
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
        assert!(!video.observe_bandwidth(true, start + Duration::from_secs(1)));
        assert!(video.observe_bandwidth(true, start + Duration::from_millis(1500)));
        let reduced = video.settings(&preferred);
        // 原画模式只降帧率：分辨率与画质保持不变，避免重开编码器与整帧重同步。
        assert_eq!(reduced.max_width, preferred.max_width);
        assert_eq!(reduced.quality, preferred.quality);
        assert!(reduced.target_fps < preferred.target_fps);
        assert!(video.observe_bandwidth(false, start + Duration::from_secs(7)));
        assert_eq!(video.settings(&preferred), preferred);
    }

    #[test]
    fn recovery_waits_for_every_congestion_signal() {
        let start = Instant::now();
        let mut video = AdaptiveVideo::new(start);
        assert!(!video.observe_bandwidth(true, start + Duration::from_secs(1)));
        assert!(video.observe_bandwidth(true, start + Duration::from_millis(1500)));
        assert!(!video.observe(true, start + Duration::from_secs(3)));
        // Bandwidth cleared, but the recent writer pressure holds the level.
        assert!(!video.observe_bandwidth(false, start + Duration::from_secs(7)));
        // 原画偏好下分辨率不参与降级，压力只压帧率。
        assert_eq!(video.settings(&QualityUpdate::default()).max_width, 3840);
        assert!(video.observe_bandwidth(false, start + Duration::from_secs(9)));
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
        assert!(!video.observe(true, start + Duration::from_secs(1)));
        assert!(video.observe(true, start + Duration::from_millis(1100)));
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
        assert!(!video.observe_bandwidth(true, start + Duration::from_secs(1)));
        assert!(video.observe_bandwidth(true, start + Duration::from_millis(1500)));
        let reduced = video.settings(&preferred);
        assert!(reduced.target_fps < preferred.target_fps);
        assert!(reduced.target_fps >= MIN_ADAPTIVE_FPS as u8);
    }

    #[test]
    fn bandwidth_meter_ignores_warmup_and_tiny_demand() {
        let start = Instant::now();
        let mut meter = BandwidthMeter::new();
        // Warm-up: demand 2 MiB/s but only ~7% of it drains. Until the first
        // two rate windows have folded no verdict may be emitted.
        for sample in 0..8 {
            assert!(
                !meter.congested(100_000, 20, start + Duration::from_millis(250) * sample),
                "warm-up sample {sample} emitted a premature verdict"
            );
        }
        // A stream whose demand stays under the floor never triggers adaptation.
        let mut tiny = BandwidthMeter::new();
        sample_window(&mut tiny, start, Duration::from_millis(500), 12, 2_000, 4);
        assert!(!tiny.congested(2_000, 4, start + Duration::from_secs(9)));
    }

    #[test]
    fn bandwidth_meter_flags_and_clears_congestion() {
        let start = Instant::now();
        let mut meter = BandwidthMeter::new();
        // 100 KiB frames at a 20 fps target demand ~2 MiB/s; delivery at one
        // frame per 250 ms only drains ~400 KiB/s.
        let mut verdicts = Vec::new();
        for sample in 0..16 {
            verdicts.push(meter.congested(
                100_000,
                20,
                start + Duration::from_millis(250) * sample,
            ));
        }
        assert!(verdicts.iter().take(8).all(|v| !v));
        assert!(verdicts.iter().skip(8).all(|v| *v));
        // Draining faster than the demand clears the flag again.
        let mut still = true;
        let mut now = start + Duration::from_secs(4);
        for _ in 0..300 {
            still = meter.congested(120_000, 20, now);
            now += Duration::from_millis(45);
        }
        assert!(!still);
    }
}
