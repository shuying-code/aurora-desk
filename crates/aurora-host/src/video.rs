use std::time::{Duration, Instant};

use aurora_proto::QualityUpdate;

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
