//! Deadline accounting for a fixed-rate tick. Tick k is due at
//! `start + k * period`; how late it ran is measured against that schedule,
//! not against the tick before, so a late tick does not move the ones after
//! it. A tick later than a whole period has missed its deadline. This part has
//! no QNX calls, so it is tested on any host.

use std::time::{Duration, Instant};

/// What the ticks so far have looked like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeadlineStats {
    pub period: Duration,
    pub ticks: u64,
    /// Ticks that ran a whole period or more after they were due.
    pub missed: u64,
    /// The least lateness: a steady offset, such as the timer rounding to the
    /// system clock's tick, shows here; `late_max - late_min` is the jitter.
    pub late_min: Duration,
    pub late_max: Duration,
    pub late_total: Duration,
}

impl DeadlineStats {
    pub fn late_mean(&self) -> Duration {
        if self.ticks == 0 {
            return Duration::ZERO;
        }
        self.late_total / u32::try_from(self.ticks).unwrap_or(u32::MAX)
    }

    /// One line, as the stats file shows it.
    pub fn line(&self) -> String {
        format!(
            "period_us {} ticks {} missed {} late_min_us {} late_max_us {} late_mean_us {}\n",
            self.period.as_micros(),
            self.ticks,
            self.missed,
            self.late_min.as_micros(),
            self.late_max.as_micros(),
            self.late_mean().as_micros()
        )
    }
}

/// One timer expiry, as a tick's handler sees it.
#[derive(Clone, Copy, Debug)]
pub struct Tick {
    /// 1 for the first tick.
    pub index: u64,
    /// How long after its due time this tick ran.
    pub late: Duration,
    /// The statistics including this tick.
    pub stats: DeadlineStats,
}

pub struct Pace {
    start: Instant,
    stats: DeadlineStats,
}

impl Pace {
    /// A schedule whose first tick is due one `period` after `start`.
    pub fn new(period: Duration, start: Instant) -> Self {
        Pace { start, stats: DeadlineStats { period, ..DeadlineStats::default() } }
    }

    /// Records the next tick, which ran at `now`.
    pub fn tick(&mut self, now: Instant) -> Tick {
        let s = &mut self.stats;
        s.ticks += 1;
        let due = self.start + s.period.saturating_mul(u32::try_from(s.ticks).unwrap_or(u32::MAX));
        let late = now.saturating_duration_since(due);
        if late >= s.period {
            s.missed += 1;
        }
        s.late_min = if s.ticks == 1 { late } else { s.late_min.min(late) };
        s.late_max = s.late_max.max(late);
        s.late_total += late;
        Tick { index: s.ticks, late, stats: *s }
    }

    pub fn stats(&self) -> DeadlineStats {
        self.stats
    }

    /// When the next tick is due.
    pub fn next_due(&self) -> Instant {
        self.start + self.stats.period.saturating_mul(u32::try_from(self.stats.ticks + 1).unwrap_or(u32::MAX))
    }
}

/// Calls `tick` every `period` on the calling thread, forever, sleeping until
/// each tick is due. A tick that runs late does not move the ones after it; a
/// thread that falls behind runs the ticks it owes back to back. A panic in
/// `tick` ends that tick only.
pub fn run_every(period: Duration, mut tick: impl FnMut(&Tick)) -> ! {
    let mut pace = Pace::new(period, Instant::now());
    loop {
        let due = pace.next_due();
        let mut now = Instant::now();
        while now < due {
            std::thread::sleep(due - now);
            now = Instant::now();
        }
        let t = pace.tick(now);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tick(&t)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn on_time_ticks_are_not_late() {
        let t0 = Instant::now();
        let mut p = Pace::new(10 * MS, t0);
        for k in 1..=5u32 {
            let t = p.tick(t0 + 10 * MS * k);
            assert_eq!(t.index, u64::from(k));
            assert_eq!(t.late, Duration::ZERO);
        }
        assert_eq!(p.stats().missed, 0);
        assert_eq!(p.stats().late_max, Duration::ZERO);
    }

    #[test]
    fn lateness_is_against_the_schedule_not_the_last_tick() {
        let t0 = Instant::now();
        let mut p = Pace::new(10 * MS, t0);
        assert_eq!(p.tick(t0 + 13 * MS).late, 3 * MS);
        // the second tick is due at 20 ms whatever the first did
        assert_eq!(p.tick(t0 + 21 * MS).late, MS);
        assert_eq!(p.stats().late_max, 3 * MS);
        assert_eq!(p.stats().late_mean(), 2 * MS);
    }

    #[test]
    fn a_tick_a_period_late_misses_its_deadline() {
        let t0 = Instant::now();
        let mut p = Pace::new(10 * MS, t0);
        p.tick(t0 + 19 * MS); // 9 ms late: made it
        p.tick(t0 + 30 * MS); // 10 ms late: missed
        p.tick(t0 + 30 * MS); // the third, due at 30, on time
        let s = p.stats();
        assert_eq!((s.ticks, s.missed), (3, 1));
    }

    #[test]
    fn the_next_tick_is_due_on_the_schedule() {
        let t0 = Instant::now();
        let mut p = Pace::new(10 * MS, t0);
        assert_eq!(p.next_due(), t0 + 10 * MS);
        p.tick(t0 + 17 * MS);
        assert_eq!(p.next_due(), t0 + 20 * MS);
    }

    #[test]
    fn early_wakeups_count_as_on_time() {
        let t0 = Instant::now();
        let mut p = Pace::new(10 * MS, t0);
        assert_eq!(p.tick(t0 + 9 * MS).late, Duration::ZERO);
    }

    #[test]
    fn the_stats_line() {
        let t0 = Instant::now();
        let mut p = Pace::new(10 * MS, t0);
        p.tick(t0 + 12 * MS);
        p.tick(t0 + 34 * MS);
        assert_eq!(p.stats().line(), "period_us 10000 ticks 2 missed 1 late_min_us 2000 late_max_us 14000 late_mean_us 8000\n");
    }

    #[test]
    fn the_least_lateness_separates_offset_from_jitter() {
        let t0 = Instant::now();
        let mut p = Pace::new(10 * MS, t0);
        p.tick(t0 + 10 * MS + 600 * Duration::from_micros(1));
        p.tick(t0 + 20 * MS + 650 * Duration::from_micros(1));
        p.tick(t0 + 30 * MS + 580 * Duration::from_micros(1));
        let s = p.stats();
        assert_eq!(s.late_min, Duration::from_micros(580));
        assert_eq!(s.late_max - s.late_min, Duration::from_micros(70));
    }

    #[test]
    fn no_ticks_has_no_mean() {
        assert_eq!(Pace::new(MS, Instant::now()).stats().late_mean(), Duration::ZERO);
    }
}
