//! How long a whole-file scan took, and how to say it.
//!
//! The number lives next to the hit count in the status bar, because it is the
//! second half of the same sentence: how many, and how long. It is *not* in the
//! find strip — a duration is the conclusion of a query, not part of the query,
//! and putting it in the input row would cost the row a fixed-width slot and
//! push the steppers sideways.
//!
//! Two rules the rest of the app relies on:
//!
//! - Only the scan whose result is actually shown reports a duration. A scan
//!   superseded by a newer pattern is dropped along with its timing, so a
//!   duration can never be attached to hits it did not produce.
//! - The duration is cleared wherever the hits are cleared (new file, encoding
//!   change, empty query). Otherwise a fresh file would inherit the previous
//!   one's milliseconds.
//!
//! No GPUI in this module: it is pure state plus formatting, so the tests can
//! assert the exact strings without a window.

use std::time::{Duration, Instant};

/// A scan in flight: when it began, and whether it is still running.
///
/// `started` is set by the scan itself, not by the keystroke that asked for it,
/// so the time spent queued behind another scan is not billed to this one.
#[derive(Debug, Clone, Default)]
pub struct FindTiming {
  started: Option<Instant>,
  /// The last completed scan's duration.
  pub elapsed: Duration,
  /// A completed scan is on screen. Without this the status bar has nothing to
  /// say, and must stay silent rather than print `<1 ms` for "never ran".
  pub finished: bool,
  /// The last scan ended in an error (a regex that does not compile). A failed
  /// scan reports no duration: nothing was scanned.
  pub failed: bool,
}

impl FindTiming {
  pub fn new() -> Self {
    Self::default()
  }

  /// Begin timing. Called immediately before the engine call, inside the
  /// background task, so scheduler latency is not counted.
  pub fn begin(&mut self) -> Instant {
    let now = Instant::now();
    self.started = Some(now);
    // A new scan owns the slot: the previous result is no longer what is being
    // shown, so its number goes now rather than lingering next to "查找中".
    self.finished = false;
    self.failed = false;
    now
  }

  /// Record a completed scan. `elapsed` is what the background task measured.
  pub fn finish(&mut self, elapsed: Duration, failed: bool) {
    self.started = None;
    self.elapsed = elapsed;
    self.finished = !failed;
    self.failed = failed;
  }

  /// Drop everything. Called wherever the hits are dropped.
  pub fn clear(&mut self) {
    self.started = None;
    self.elapsed = Duration::ZERO;
    self.finished = false;
    self.failed = false;
  }

  /// Milliseconds since [`begin`], for the live readout. `None` when idle.
  pub fn running_ms(&self) -> Option<u128> {
    self.started.map(|at| at.elapsed().as_millis())
  }

  pub fn is_running(&self) -> bool {
    self.started.is_some()
  }

  /// Whether there is anything to put in the status bar.
  pub fn has_reading(&self) -> bool {
    self.started.is_some() || self.finished || self.failed
  }
}

/// Format a duration the way the status bar shows it.
///
/// The thresholds are not cosmetic. Sub-millisecond is reported as `<1 ms`
/// because "0 ms" claims a measurement that did not happen; from one second on
/// the reading keeps two decimals while running (so it visibly moves) and drops
/// to one decimal past ten seconds (so it does not flicker).
pub fn format_duration(elapsed: Duration, running: bool) -> String {
  let ms = elapsed.as_millis();
  if running {
    if ms < 10_000 {
      return format!("{:.2} s", elapsed.as_secs_f64());
    }
    return format!("{} s", elapsed.as_secs());
  }
  if ms < 1 {
    return "<1 ms".to_string();
  }
  if ms < 1_000 {
    return format!("{ms} ms");
  }
  if ms < 10_000 {
    return format!("{:.2} s", elapsed.as_secs_f64());
  }
  format!("{:.1} s", elapsed.as_secs_f64())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn sub_millisecond_is_not_zero() {
    assert_eq!(format_duration(Duration::from_micros(400), false), "<1 ms");
  }

  #[test]
  fn whole_milliseconds_have_no_decimals() {
    assert_eq!(format_duration(Duration::from_millis(632), false), "632 ms");
  }

  #[test]
  fn seconds_keep_two_decimals_up_to_ten() {
    assert_eq!(format_duration(Duration::from_millis(1240), false), "1.24 s");
    assert_eq!(format_duration(Duration::from_millis(9940), false), "9.94 s");
  }

  #[test]
  fn past_ten_seconds_drops_to_one_decimal() {
    assert_eq!(format_duration(Duration::from_millis(12_840), false), "12.8 s");
  }

  #[test]
  fn a_running_scan_always_shows_hundredths_under_ten_seconds() {
    assert_eq!(format_duration(Duration::from_millis(0), true), "0.00 s");
    assert_eq!(format_duration(Duration::from_millis(420), true), "0.42 s");
  }

  #[test]
  fn a_running_scan_counts_whole_seconds_past_ten() {
    assert_eq!(format_duration(Duration::from_millis(12_400), true), "12 s");
  }

  #[test]
  fn a_new_scan_clears_the_previous_reading() {
    let mut timing = FindTiming::new();
    timing.begin();
    timing.finish(Duration::from_millis(86), false);
    assert!(timing.finished);
    assert!(timing.has_reading());

    timing.begin();
    assert!(!timing.finished, "the old number must not survive a new scan");
    assert!(!timing.has_reading() || timing.is_running());
  }

  #[test]
  fn a_failed_scan_has_no_duration() {
    let mut timing = FindTiming::new();
    timing.begin();
    timing.finish(Duration::from_micros(8), true);
    assert!(timing.failed);
    assert!(!timing.finished, "nothing was scanned, so nothing is reported");
  }

  #[test]
  fn clearing_forgets_everything() {
    let mut timing = FindTiming::new();
    timing.begin();
    timing.finish(Duration::from_millis(632), false);
    timing.clear();
    assert!(!timing.has_reading());
    assert_eq!(timing.elapsed, Duration::ZERO);
    assert!(timing.running_ms().is_none());
  }
}
