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
/// Any adaptation step is spaced by this minimum interval so the send-pressure
/// and produce-pressure paths cannot double-escalate at the same moment.
const CHANGE_STEP: Duration = Duration::from_millis(500);
const RECOVERY_INTERVAL: Duration = Duration::from_secs(5);
const MAX_LEVEL: u8 = 3;

pub(crate) struct AdaptiveVideo {
    level: u8,
    last_replaced: Option<Instant>,
    last_slow: Option<Instant>,
    last_change: Instant,
}

impl AdaptiveVideo {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            level: 0,
            last_replaced: None,
            last_slow: None,
            last_change: now,
        }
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
            && self
                .last_replaced
                .is_none_or(|at| now.duration_since(at) >= RECOVERY_INTERVAL)
            && self
                .last_slow
                .is_none_or(|at| now.duration_since(at) >= RECOVERY_INTERVAL)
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
            && self
                .last_slow
                .is_none_or(|at| now.duration_since(at) >= RECOVERY_INTERVAL)
            && self
                .last_replaced
                .is_none_or(|at| now.duration_since(at) >= RECOVERY_INTERVAL)
        {
            self.level -= 1;
            self.last_change = now;
            return true;
        }
        false
    }

    pub(crate) fn settings(&self, preferred: &QualityUpdate) -> QualityUpdate {
        let level = u32::from(self.level);
        let width = preferred.max_width * (100 - level * 15) / 100;
        let fps = u32::from(preferred.target_fps) * (100 - level * 20) / 100;
        QualityUpdate {
            quality: preferred.quality.saturating_sub(self.level * 10).max(20),
            max_width: width.max(preferred.max_width.min(480)),
            target_fps: fps.max(u32::from(preferred.target_fps.min(5))) as u8,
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
            monitor_id: Some(2),
            ..QualityUpdate::default()
        };
        assert!(!video.observe(true, start + Duration::from_secs(1)));
        assert!(video.observe(true, start + Duration::from_millis(1100)));
        let reduced = video.settings(&preferred);
        assert!(reduced.max_width < preferred.max_width);
        assert!(reduced.target_fps < preferred.target_fps);
        assert!(reduced.quality < preferred.quality);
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
            monitor_id: Some(2),
            ..QualityUpdate::default()
        };
        assert!(!video.observe_produce(true, start + Duration::from_secs(1)));
        assert!(video.observe_produce(true, start + Duration::from_millis(1500)));
        let reduced = video.settings(&preferred);
        assert!(reduced.max_width < preferred.max_width);
        assert!(reduced.target_fps < preferred.target_fps);
        assert!(reduced.quality < preferred.quality);
        assert!(video.observe_produce(false, start + Duration::from_millis(7000)));
        assert_eq!(video.settings(&preferred), preferred);
    }
}
