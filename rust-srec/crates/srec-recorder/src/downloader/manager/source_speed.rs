//! Notices a source that stays connected but delivers media slower than it is
//! broadcast, so the recording falls behind and loses parts.

use std::collections::VecDeque;
use std::sync::Arc;

use dashmap::DashMap;

/// How long a source is observed before it is judged, in seconds. Shorter dips
/// come from the broadcaster's own connection and pass by themselves.
const WINDOW_SECS: f64 = 180.0;

/// Spacing of the samples kept over the window, in seconds.
const SAMPLE_SPACING_SECS: f64 = 5.0;

/// A source below this share of real time is slow.
const SLOW_RATIO: f64 = 0.7;

/// A source at or above this share of real time keeps up.
const HEALTHY_RATIO: f64 = 0.9;

/// Slow sources a session leaves in a row. When no source it was moved to keeps
/// up, the bottleneck is on this side, and moving again would only split the
/// recording into more files.
const MAX_CONSECUTIVE_SWITCHES: u32 = 2;

/// Slow sources each session has left since one last kept up.
pub(super) type SlowSourceSwitches = Arc<DashMap<String, u32>>;

/// Watches the delivery speed of one download attempt.
pub(super) struct SourceSpeedMonitor {
    session_id: String,
    switches: SlowSourceSwitches,
    /// `(elapsed, media)` seconds since the attempt started, oldest first.
    samples: VecDeque<(f64, f64)>,
}

impl SourceSpeedMonitor {
    pub(super) fn new(session_id: String, switches: SlowSourceSwitches) -> Self {
        Self {
            session_id,
            switches,
            samples: VecDeque::new(),
        }
    }

    /// Starts over, for a source the engine just moved to.
    pub(super) fn restart(&mut self) {
        self.samples.clear();
    }

    /// Records how much media arrived by `elapsed_secs` into the attempt.
    /// Returns the share of real time a slow source delivered, once per
    /// attempt, when the session may leave it.
    ///
    /// A window without any media is not judged: engines that cannot measure
    /// media report none, and a stalled connection has its own timeouts.
    pub(super) fn observe(&mut self, elapsed_secs: f64, media_secs: f64) -> Option<f64> {
        if let Some(&(last_elapsed, last_media)) = self.samples.back() {
            if elapsed_secs - last_elapsed < SAMPLE_SPACING_SECS {
                return None;
            }
            if media_secs < last_media {
                self.samples.clear();
            }
        }
        self.samples.push_back((elapsed_secs, media_secs));
        // Keep one sample at or before the start of the window.
        while self
            .samples
            .get(1)
            .is_some_and(|(elapsed, _)| elapsed_secs - elapsed >= WINDOW_SECS)
        {
            self.samples.pop_front();
        }

        let &(start_elapsed, start_media) = self.samples.front()?;
        let (elapsed, media) = (elapsed_secs - start_elapsed, media_secs - start_media);
        if elapsed < WINDOW_SECS || media <= 0.0 {
            return None;
        }
        let ratio = media / elapsed;
        if ratio >= HEALTHY_RATIO {
            self.switches.remove(&self.session_id);
            return None;
        }
        if ratio >= SLOW_RATIO {
            return None;
        }
        let mut switches = self.switches.entry(self.session_id.clone()).or_insert(0);
        if *switches >= MAX_CONSECUTIVE_SWITCHES {
            return None;
        }
        *switches += 1;
        Some(ratio)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds `secs` seconds of delivery at `ratio` and returns the first
    /// verdict.
    fn deliver(monitor: &mut SourceSpeedMonitor, from: f64, secs: u32, ratio: f64) -> Option<f64> {
        let media = monitor.samples.back().map_or(0.0, |(_, media)| *media);
        (1..=secs).find_map(|second| {
            let second = f64::from(second);
            monitor.observe(from + second, media + second * ratio)
        })
    }

    fn monitor(switches: &SlowSourceSwitches) -> SourceSpeedMonitor {
        SourceSpeedMonitor::new("session".to_owned(), Arc::clone(switches))
    }

    #[test]
    fn only_a_lasting_slowdown_is_reported() {
        let switches = SlowSourceSwitches::default();

        let mut dip = monitor(&switches);
        assert_eq!(deliver(&mut dip, 0.0, 600, 1.0), None);
        assert_eq!(deliver(&mut dip, 600.0, 45, 0.1), None);
        assert_eq!(deliver(&mut dip, 645.0, 600, 1.0), None);

        let ratio = deliver(&mut dip, 1245.0, 600, 0.5).expect("a slow source is reported");
        assert!(ratio < SLOW_RATIO, "{ratio}");

        // An engine that does not measure media says nothing about the source.
        assert_eq!(deliver(&mut monitor(&switches), 0.0, 600, 0.0), None);
    }

    #[test]
    fn a_session_stops_leaving_sources_until_one_keeps_up() {
        let switches = SlowSourceSwitches::default();
        let slow = || deliver(&mut monitor(&switches), 0.0, 300, 0.5).is_some();

        assert!(slow());
        assert!(slow());
        assert!(!slow());
        assert_eq!(deliver(&mut monitor(&switches), 0.0, 300, 1.0), None);
        assert!(slow());
    }
}
