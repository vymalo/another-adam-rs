//! The rules of the CPU guard: pure, so a table of cases proves them. No clock, no cluster, no I/O.
//!
//! A run pod is *suspect* while its CPU is at or above [`Thresholds::high_fraction`] of its budget
//! **and** no tool has been active for [`Thresholds::quiet`]. It is *flagged* ([`Rule::R1`]) once it
//! has been suspect for [`Thresholds::sustained`] with no gap in the samples. A sample below the
//! line, any tool activity, a gap, or metrics that cannot be read, starts the window again.
//!
//! [`Rule::R2`] only warns: the CPU line held for [`Thresholds::warn`] **even with tool activity**
//! (a long build is legitimate, so it never stops anything). It is off unless `warn` is set.
//!
//! A pod is not judged during [`Thresholds::warmup`] after it is ready (image pull and unpack burn
//! CPU). Unreadable metrics are [`Verdict::Unknown`], never a flag: a failure to look is not a
//! finding.

use std::time::{Duration, Instant};

/// The numbers the rules need. [`Thresholds::default`] is the deployment's default; the bounds are
/// [`Thresholds::check`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thresholds {
    /// How often a pod is sampled (`sampleSecs`, 30).
    pub sample: Duration,
    /// The fraction of the CPU budget that counts as high (`highFraction`, 0.8).
    pub high_fraction: f64,
    /// How long no tool may have been active for the pod to be quiet (`quietSecs`, 300).
    pub quiet: Duration,
    /// How long the pod must be suspect to be flagged (`sustainedSecs`, 600).
    pub sustained: Duration,
    /// Samples this long after the pod is ready are ignored (`warmupSecs`, 120).
    pub warmup: Duration,
    /// How long the CPU must be high, whatever the tools do, for [`Rule::R2`]; `None` is off
    /// (`warnSecs`, 0).
    pub warn: Option<Duration>,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            sample: Duration::from_secs(30),
            high_fraction: 0.8,
            quiet: Duration::from_secs(300),
            sustained: Duration::from_secs(600),
            warmup: Duration::from_secs(120),
            warn: None,
        }
    }
}

impl Thresholds {
    /// The first thing wrong with the numbers, in a sentence that names the setting, or `Ok`.
    ///
    /// # Errors
    ///
    /// A text naming the setting that is out of its bounds.
    pub fn check(&self) -> Result<(), String> {
        let secs = |d: Duration| d.as_secs();
        let within = |name: &str, value: u64, lo: u64, hi: u64| {
            if (lo..=hi).contains(&value) {
                Ok(())
            } else {
                Err(format!("{name} is {value}, and must be {lo} to {hi}"))
            }
        };
        within("sampleSecs", secs(self.sample), 10, 300)?;
        if !(0.5..=1.0).contains(&self.high_fraction) {
            return Err(format!(
                "highFraction is {}, and must be 0.5 to 1.0",
                self.high_fraction
            ));
        }
        within("quietSecs", secs(self.quiet), 60, 3600)?;
        within("sustainedSecs", secs(self.sustained), 120, 7200)?;
        if self.sustained < self.sample * 2 {
            return Err("sustainedSecs must be at least 2 x sampleSecs".to_owned());
        }
        within("warmupSecs", secs(self.warmup), 0, 900)?;
        if let Some(warn) = self.warn {
            within("warnSecs", secs(warn), 600, 86400)?;
        }
        Ok(())
    }

    /// The longest pause between two samples that is not a gap.
    fn gap(&self) -> Duration {
        self.sample * 2
    }
}

/// Which rule flagged a pod.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// Sustained high CPU with no tool activity: may stop the run.
    R1,
    /// High CPU for a long time, with or without tool activity: warns only.
    R2,
}

impl Rule {
    /// The label and log value: `R1`, `R2`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::R1 => "R1",
            Self::R2 => "R2",
        }
    }
}

/// What the run's tools were doing when a pod was sampled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activity {
    /// A command the run is waiting on is alive in the pod. An unreadable pod counts as `true`: a
    /// failure to ask is never idleness.
    pub foreground: bool,
    /// How long ago the run last used the pod (a tool call, a kill).
    pub since_last_call: Duration,
}

impl Activity {
    /// Tools are not active: no foreground command, and none used the pod for `quiet`.
    pub fn is_quiet(&self, quiet: Duration) -> bool {
        !self.foreground && self.since_last_call >= quiet
    }
}

/// What one look at a pod saw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Observation {
    /// The CPU could not be read, or the pod has no budget to measure against.
    Unavailable,
    /// The CPU as a fraction of the pod's budget, and what the tools were doing.
    Sample {
        /// `1.0` is all of the budget.
        fraction: f64,
        /// What the run's tools were doing.
        activity: Activity,
    },
}

/// What a flag says: numbers only.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Finding {
    /// The rule that flagged.
    pub rule: Rule,
    /// The mean fraction over the window.
    pub mean_fraction: f64,
    /// The lowest fraction in the window.
    pub min_fraction: f64,
    /// How long the window ran.
    pub window: Duration,
    /// How many samples it holds.
    pub samples: u32,
    /// How long the tools had been quiet at the last sample.
    pub quiet_for: Duration,
}

/// The verdict on one look at a pod.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    /// Inside the warm-up: not judged.
    Warming,
    /// Nothing to see.
    Normal,
    /// High and quiet, for less than `sustained`.
    Suspect,
    /// The CPU could not be read: not judged, and the window starts again.
    Unknown,
    /// [`Rule::R1`]: sustained high CPU with no tool activity. The caller's action decides what
    /// follows (flag, or stop).
    Flag(Finding),
    /// [`Rule::R2`]: warn only. Never a reason to stop a run.
    Warn(Finding),
}

/// A run of consecutive samples that meet a condition.
#[derive(Debug, Clone, Copy)]
struct Span {
    start: Instant,
    sum: f64,
    min: f64,
    samples: u32,
}

impl Span {
    fn begin(now: Instant, fraction: f64) -> Self {
        Self {
            start: now,
            sum: fraction,
            min: fraction,
            samples: 1,
        }
    }

    fn add(&mut self, fraction: f64) {
        self.sum += fraction;
        self.min = self.min.min(fraction);
        self.samples += 1;
    }

    fn finding(&self, rule: Rule, now: Instant, quiet_for: Duration) -> Finding {
        Finding {
            rule,
            mean_fraction: self.sum / f64::from(self.samples),
            min_fraction: self.min,
            window: now.saturating_duration_since(self.start),
            samples: self.samples,
            quiet_for,
        }
    }
}

/// The state of one pod: what it needs between two looks. A new pod, and a pod made again for the
/// same run, starts with [`PodWindow::new`], so a restart resets everything.
#[derive(Debug, Clone)]
pub struct PodWindow {
    ready_at: Instant,
    last: Option<Instant>,
    suspect: Option<Span>,
    high: Option<Span>,
}

impl PodWindow {
    /// The state of a pod that became ready at `ready_at`.
    pub fn new(ready_at: Instant) -> Self {
        Self {
            ready_at,
            last: None,
            suspect: None,
            high: None,
        }
    }

    fn restart(&mut self) {
        self.last = None;
        self.suspect = None;
        self.high = None;
    }

    /// The verdict on `observation`, seen at `now`.
    pub fn judge(
        &mut self,
        observation: Observation,
        config: &Thresholds,
        now: Instant,
    ) -> Verdict {
        if now.saturating_duration_since(self.ready_at) < config.warmup {
            return Verdict::Warming;
        }
        let Observation::Sample { fraction, activity } = observation else {
            self.restart();
            return Verdict::Unknown;
        };
        // Samples further apart than a gap do not make a window: the pod was not watched between.
        if self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) > config.gap())
        {
            self.restart();
        }
        self.last = Some(now);

        let high = fraction >= config.high_fraction;
        let quiet = activity.is_quiet(config.quiet);
        let quiet_for = if activity.foreground {
            Duration::ZERO
        } else {
            activity.since_last_call
        };

        self.suspect = match (high && quiet, self.suspect.take()) {
            (true, Some(mut span)) => {
                span.add(fraction);
                Some(span)
            }
            (true, None) => Some(Span::begin(now, fraction)),
            (false, _) => None,
        };
        self.high = match (high && config.warn.is_some(), self.high.take()) {
            (true, Some(mut span)) => {
                span.add(fraction);
                Some(span)
            }
            (true, None) => Some(Span::begin(now, fraction)),
            (false, _) => None,
        };

        if let Some(span) = self.suspect
            && now.saturating_duration_since(span.start) >= config.sustained
        {
            self.suspect = None;
            return Verdict::Flag(span.finding(Rule::R1, now, quiet_for));
        }
        if let (Some(span), Some(warn)) = (self.high, config.warn)
            && now.saturating_duration_since(span.start) >= warn
        {
            self.high = None;
            return Verdict::Warn(span.finding(Rule::R2, now, quiet_for));
        }
        if self.suspect.is_some() {
            Verdict::Suspect
        } else {
            Verdict::Normal
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: Duration = Duration::from_secs(30);

    fn quiet() -> Activity {
        Activity {
            foreground: false,
            since_last_call: Duration::from_secs(3600),
        }
    }

    fn sample(fraction: f64, activity: Activity) -> Observation {
        Observation::Sample { fraction, activity }
    }

    /// A pod that has been ready for ten minutes at the start of each test.
    struct Rig {
        base: Instant,
        at: Duration,
        window: PodWindow,
        config: Thresholds,
    }

    impl Rig {
        fn new(config: Thresholds) -> Self {
            let base = Instant::now();
            Self {
                base,
                at: Duration::from_secs(600),
                window: PodWindow::new(base),
                config,
            }
        }

        fn look(&mut self, observation: Observation) -> Verdict {
            self.at += SAMPLE;
            self.window
                .judge(observation, &self.config, self.base + self.at)
        }

        fn skip(&mut self, by: Duration) {
            self.at += by;
        }
    }

    fn is_flag(v: Verdict) -> bool {
        matches!(v, Verdict::Flag(_))
    }

    #[test]
    fn a_saturated_quiet_pod_is_flagged_after_sustained_and_not_a_second_earlier() {
        let mut rig = Rig::new(Thresholds::default());
        // sustained is 600 s: the first suspect sample starts the window, the flag is 600 s later.
        assert_eq!(rig.look(sample(0.95, quiet())), Verdict::Suspect);
        for _ in 0..19 {
            assert_eq!(rig.look(sample(0.95, quiet())), Verdict::Suspect);
        }
        let Verdict::Flag(finding) = rig.look(sample(0.95, quiet())) else {
            panic!("expected a flag at 600 s");
        };
        assert_eq!(finding.rule, Rule::R1);
        assert_eq!(finding.window, Duration::from_secs(600));
        assert_eq!(finding.samples, 21);
        assert!((finding.mean_fraction - 0.95).abs() < 1e-9);
        assert!((finding.min_fraction - 0.95).abs() < 1e-9);
        // Once per window: the next sample opens a new one.
        assert_eq!(rig.look(sample(0.95, quiet())), Verdict::Suspect);
    }

    #[test]
    fn the_line_is_inclusive_and_below_it_is_normal() {
        let mut rig = Rig::new(Thresholds::default());
        assert_eq!(rig.look(sample(0.79, quiet())), Verdict::Normal);
        assert_eq!(rig.look(sample(0.8, quiet())), Verdict::Suspect);
    }

    #[test]
    fn a_pod_that_is_idle_at_five_percent_is_normal_for_ever() {
        let mut rig = Rig::new(Thresholds::default());
        for _ in 0..1000 {
            assert_eq!(rig.look(sample(0.05, quiet())), Verdict::Normal);
        }
    }

    #[test]
    fn a_foreground_build_for_an_hour_is_normal() {
        let mut rig = Rig::new(Thresholds::default());
        let building = Activity {
            foreground: true,
            since_last_call: Duration::from_secs(3600),
        };
        for _ in 0..120 {
            assert_eq!(rig.look(sample(1.0, building)), Verdict::Normal);
        }
    }

    #[test]
    fn a_recent_tool_call_is_activity_even_with_no_foreground_command() {
        let mut rig = Rig::new(Thresholds::default());
        let recent = Activity {
            foreground: false,
            since_last_call: Duration::from_secs(299),
        };
        assert_eq!(rig.look(sample(1.0, recent)), Verdict::Normal);
        let edge = Activity {
            foreground: false,
            since_last_call: Duration::from_secs(300),
        };
        assert_eq!(rig.look(sample(1.0, edge)), Verdict::Suspect);
    }

    #[test]
    fn tool_activity_resets_the_window() {
        let mut rig = Rig::new(Thresholds::default());
        for _ in 0..15 {
            rig.look(sample(1.0, quiet()));
        }
        let active = Activity {
            foreground: true,
            since_last_call: Duration::ZERO,
        };
        assert_eq!(rig.look(sample(1.0, active)), Verdict::Normal);
        // A full window is needed again.
        for _ in 0..20 {
            assert!(!is_flag(rig.look(sample(1.0, quiet()))));
        }
        assert!(is_flag(rig.look(sample(1.0, quiet()))));
    }

    #[test]
    fn a_sample_below_the_line_resets_the_window() {
        let mut rig = Rig::new(Thresholds::default());
        for _ in 0..15 {
            rig.look(sample(1.0, quiet()));
        }
        assert_eq!(rig.look(sample(0.1, quiet())), Verdict::Normal);
        for _ in 0..20 {
            assert!(!is_flag(rig.look(sample(1.0, quiet()))));
        }
        assert!(is_flag(rig.look(sample(1.0, quiet()))));
    }

    #[test]
    fn a_gap_in_the_samples_restarts_the_window() {
        let mut rig = Rig::new(Thresholds::default());
        for _ in 0..15 {
            rig.look(sample(1.0, quiet()));
        }
        // Three minutes with no look at the pod: more than two sample periods.
        rig.skip(Duration::from_secs(180));
        assert_eq!(rig.look(sample(1.0, quiet())), Verdict::Suspect);
        for _ in 0..19 {
            assert!(!is_flag(rig.look(sample(1.0, quiet()))));
        }
        assert!(is_flag(rig.look(sample(1.0, quiet()))));
    }

    #[test]
    fn warm_up_samples_are_ignored_and_leave_no_state() {
        let mut rig = Rig::new(Thresholds::default());
        rig.at = Duration::ZERO;
        // 30, 60, 90 s after ready are inside the 120 s warm-up.
        for _ in 0..3 {
            assert_eq!(rig.look(sample(1.0, quiet())), Verdict::Warming);
        }
        // 120 s is the first judged sample, and it opens the window: the flag is 600 s later.
        assert_eq!(rig.look(sample(1.0, quiet())), Verdict::Suspect);
        for _ in 0..19 {
            assert!(!is_flag(rig.look(sample(1.0, quiet()))));
        }
        assert!(is_flag(rig.look(sample(1.0, quiet()))));
    }

    #[test]
    fn unreadable_metrics_are_unknown_never_flagged_and_restart_the_window() {
        let mut rig = Rig::new(Thresholds::default());
        for _ in 0..19 {
            rig.look(sample(1.0, quiet()));
        }
        assert_eq!(rig.look(Observation::Unavailable), Verdict::Unknown);
        // A hundred hours of unreadable metrics flag nothing.
        for _ in 0..12_000 {
            assert_eq!(rig.look(Observation::Unavailable), Verdict::Unknown);
        }
        // And the window starts again when they come back.
        assert_eq!(rig.look(sample(1.0, quiet())), Verdict::Suspect);
        for _ in 0..19 {
            assert!(!is_flag(rig.look(sample(1.0, quiet()))));
        }
    }

    #[test]
    fn r2_warns_after_warn_secs_with_activity_and_never_flags_r1() {
        let config = Thresholds {
            warn: Some(Duration::from_secs(3600)),
            ..Thresholds::default()
        };
        let mut rig = Rig::new(config);
        let building = Activity {
            foreground: true,
            since_last_call: Duration::ZERO,
        };
        let mut warned = None;
        for i in 0..130 {
            match rig.look(sample(0.9, building)) {
                Verdict::Warn(finding) => {
                    warned = Some((i, finding));
                    break;
                }
                Verdict::Flag(_) => panic!("R1 must not flag a pod with tool activity"),
                _ => {}
            }
        }
        let (i, finding) = warned.expect("R2 warns");
        assert_eq!(i, 120, "one hour after the first high sample");
        assert_eq!(finding.rule, Rule::R2);
        assert_eq!(finding.window, Duration::from_secs(3600));
    }

    #[test]
    fn r2_is_off_by_default() {
        let mut rig = Rig::new(Thresholds::default());
        let building = Activity {
            foreground: true,
            since_last_call: Duration::ZERO,
        };
        for _ in 0..500 {
            assert_eq!(rig.look(sample(1.0, building)), Verdict::Normal);
        }
    }

    #[test]
    fn a_new_window_state_carries_nothing_over() {
        // A pod made again for the run gets PodWindow::new: the old suspect time is gone.
        let mut rig = Rig::new(Thresholds::default());
        for _ in 0..19 {
            rig.look(sample(1.0, quiet()));
        }
        rig.window = PodWindow::new(rig.base + rig.at);
        assert_eq!(rig.look(sample(1.0, quiet())), Verdict::Warming);
    }

    #[test]
    fn the_bounds_are_checked_and_name_the_setting() {
        assert_eq!(Thresholds::default().check(), Ok(()));
        let bad = |change: fn(&mut Thresholds)| {
            let mut t = Thresholds::default();
            change(&mut t);
            t.check().expect_err("out of bounds")
        };
        assert!(bad(|t| t.sample = Duration::from_secs(9)).contains("sampleSecs"));
        assert!(bad(|t| t.sample = Duration::from_secs(301)).contains("sampleSecs"));
        assert!(bad(|t| t.high_fraction = 0.49).contains("highFraction"));
        assert!(bad(|t| t.high_fraction = 1.01).contains("highFraction"));
        assert!(bad(|t| t.quiet = Duration::from_secs(59)).contains("quietSecs"));
        assert!(bad(|t| t.sustained = Duration::from_secs(119)).contains("sustainedSecs"));
        assert!(bad(|t| t.sustained = Duration::from_secs(7201)).contains("sustainedSecs"));
        assert!(
            bad(|t| {
                t.sample = Duration::from_secs(100);
                t.sustained = Duration::from_secs(150);
            })
            .contains("2 x sampleSecs")
        );
        assert!(bad(|t| t.warmup = Duration::from_secs(901)).contains("warmupSecs"));
        assert!(bad(|t| t.warn = Some(Duration::from_secs(599))).contains("warnSecs"));
        assert!(bad(|t| t.warn = Some(Duration::from_secs(86401))).contains("warnSecs"));
        let ok = Thresholds {
            warn: Some(Duration::from_secs(600)),
            ..Thresholds::default()
        };
        assert_eq!(ok.check(), Ok(()));
    }
}
