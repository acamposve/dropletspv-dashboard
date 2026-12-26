//! Hysteresis-based saturation alert engine.
//!
//! Each [`AlertEngine`] owns the state of one metric. Samples carry their own
//! timestamp and staleness so the engine stays deterministic and testable.

use dropletspv_domain::{AlertLevel, AlertRule, AlertState, DomainError, Staleness};
use time::OffsetDateTime;

/// A single observation of an alertable metric.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetricObservation {
    pub value: Option<f64>,
    pub staleness: Staleness,
    pub observed_at: OffsetDateTime,
}

impl MetricObservation {
    /// A fresh observation, possibly without a value when the series is absent.
    pub fn fresh(value: Option<f64>, observed_at: OffsetDateTime) -> Self {
        Self {
            value,
            staleness: Staleness::Fresh,
            observed_at,
        }
    }

    /// A cached observation served after a fetch or freshness failure.
    pub fn stale(value: Option<f64>, observed_at: OffsetDateTime) -> Self {
        Self {
            value,
            staleness: Staleness::Stale,
            observed_at,
        }
    }

    /// An observation for which no telemetry is available.
    pub fn unavailable(observed_at: OffsetDateTime) -> Self {
        Self {
            value: None,
            staleness: Staleness::Unavailable,
            observed_at,
        }
    }
}

/// State machine for one metric's alert.
#[derive(Debug, Clone)]
pub struct AlertEngine {
    rule: AlertRule,
    state: AlertState,
    warning_pending_since: Option<OffsetDateTime>,
    critical_pending_since: Option<OffsetDateTime>,
    clear_since: Option<OffsetDateTime>,
}

impl AlertEngine {
    /// Creates an engine after validating the rule.
    pub fn new(rule: AlertRule) -> Result<Self, DomainError> {
        rule.validate()?;

        let metric = rule.metric;
        let window = rule.min_sustained;
        let state = AlertState {
            metric,
            level: AlertLevel::Ok,
            current_value: None,
            threshold: None,
            window,
            active_since: None,
            last_sample_at: None,
            suggested_action: None,
        };

        Ok(Self {
            rule,
            state,
            warning_pending_since: None,
            critical_pending_since: None,
            clear_since: None,
        })
    }

    /// Returns the rule owned by this engine.
    pub fn rule(&self) -> &AlertRule {
        &self.rule
    }

    /// Returns a snapshot of the current alert state.
    pub fn state(&self) -> AlertState {
        self.state.clone()
    }

    /// Applies one observation and returns the resulting state.
    ///
    /// Stale, unavailable, missing, non-finite and out-of-range observations reset
    /// pending timers without changing the active level. They never clear an alert.
    pub fn evaluate(&mut self, observation: MetricObservation) -> AlertState {
        let Some(value) = self.fresh_value(observation) else {
            self.reset_timers();
            return self.state();
        };

        let now = observation.observed_at;
        self.state.current_value = Some(value);
        self.state.last_sample_at = Some(now);

        self.update_pending_timers(value, now);
        self.update_clear_timer(value, now);
        self.apply_transition(value, now);

        self.state()
    }

    fn fresh_value(&self, observation: MetricObservation) -> Option<f64> {
        if observation.staleness != Staleness::Fresh {
            return None;
        }

        let value = observation.value?;
        if !value.is_finite() || !(0.0..=100.0).contains(&value) {
            return None;
        }

        Some(value)
    }

    fn update_pending_timers(&mut self, value: f64, now: OffsetDateTime) {
        if value >= self.rule.warning_threshold {
            self.warning_pending_since.get_or_insert(now);
        } else {
            self.warning_pending_since = None;
        }

        if value >= self.rule.critical_threshold {
            self.critical_pending_since.get_or_insert(now);
        } else {
            self.critical_pending_since = None;
        }
    }

    fn update_clear_timer(&mut self, value: f64, now: OffsetDateTime) {
        match self.state.level {
            AlertLevel::Ok => {
                self.clear_since = None;
            }
            AlertLevel::Warning => {
                if value <= self.rule.warning_release_threshold {
                    self.clear_since.get_or_insert(now);
                } else {
                    self.clear_since = None;
                }
            }
            AlertLevel::Critical => {
                if value <= self.rule.critical_release_threshold {
                    self.clear_since.get_or_insert(now);
                } else {
                    self.clear_since = None;
                }
            }
        }
    }

    fn apply_transition(&mut self, value: f64, now: OffsetDateTime) {
        match self.state.level {
            AlertLevel::Ok => {
                if self.elapsed(self.critical_pending_since, self.rule.min_sustained, now) {
                    self.enter_level(AlertLevel::Critical, value, now);
                } else if self.elapsed(self.warning_pending_since, self.rule.min_sustained, now) {
                    self.enter_level(AlertLevel::Warning, value, now);
                }
            }
            AlertLevel::Warning => {
                if self.elapsed(self.critical_pending_since, self.rule.min_sustained, now) {
                    self.enter_level(AlertLevel::Critical, value, now);
                } else if self.elapsed(self.clear_since, self.rule.clear_cooldown, now) {
                    self.enter_level(AlertLevel::Ok, value, now);
                }
            }
            AlertLevel::Critical => {
                if self.elapsed(self.clear_since, self.rule.clear_cooldown, now) {
                    let next_level = if value <= self.rule.warning_release_threshold {
                        AlertLevel::Ok
                    } else {
                        AlertLevel::Warning
                    };
                    self.enter_level(next_level, value, now);
                }
            }
        }
    }

    fn elapsed(
        &self,
        since: Option<OffsetDateTime>,
        duration: time::Duration,
        now: OffsetDateTime,
    ) -> bool {
        since.is_some_and(|since| now - since >= duration)
    }

    fn enter_level(&mut self, level: AlertLevel, value: f64, now: OffsetDateTime) {
        self.state.level = level;

        match level {
            AlertLevel::Ok => {
                self.state.threshold = None;
                self.state.active_since = None;
                self.state.suggested_action = None;
                self.reset_timers();
            }
            AlertLevel::Warning => {
                self.state.threshold = Some(self.rule.warning_threshold);
                self.state.active_since = Some(now);
                self.state.suggested_action = Some(self.rule.suggested_action.clone());
                self.warning_pending_since = None;
                if value < self.rule.critical_threshold {
                    self.critical_pending_since = None;
                }
                self.clear_since = None;
            }
            AlertLevel::Critical => {
                self.state.threshold = Some(self.rule.critical_threshold);
                self.state.active_since = Some(now);
                self.state.suggested_action = Some(self.rule.suggested_action.clone());
                self.reset_timers();
            }
        }
    }

    fn reset_timers(&mut self) {
        self.warning_pending_since = None;
        self.critical_pending_since = None;
        self.clear_since = None;
    }
}

#[cfg(test)]
mod tests {
    use dropletspv_domain::{AlertMetric, Staleness};
    use time::Duration;

    use super::*;

    const WARNING_WINDOW_SECONDS: i64 = 180;
    const CLEAR_COOLDOWN_SECONDS: i64 = 300;

    fn at(seconds: i64) -> OffsetDateTime {
        OffsetDateTime::UNIX_EPOCH + Duration::seconds(seconds)
    }

    fn rule() -> AlertRule {
        AlertRule {
            metric: AlertMetric::Cpu,
            warning_threshold: 75.0,
            critical_threshold: 90.0,
            warning_release_threshold: 70.0,
            critical_release_threshold: 85.0,
            min_sustained: Duration::seconds(WARNING_WINDOW_SECONDS),
            clear_cooldown: Duration::seconds(CLEAR_COOLDOWN_SECONDS),
            suggested_action: "Revisar la carga.".to_owned(),
        }
    }

    fn engine() -> AlertEngine {
        AlertEngine::new(rule()).unwrap()
    }

    fn fresh(value: f64, seconds: i64) -> MetricObservation {
        MetricObservation::fresh(Some(value), at(seconds))
    }

    fn enter_warning(engine: &mut AlertEngine) {
        engine.evaluate(fresh(80.0, 0));
        let state = engine.evaluate(fresh(80.0, 180));
        assert_eq!(state.level, AlertLevel::Warning);
    }

    fn enter_critical(engine: &mut AlertEngine) {
        engine.evaluate(fresh(95.0, 0));
        let state = engine.evaluate(fresh(95.0, 180));
        assert_eq!(state.level, AlertLevel::Critical);
    }

    #[test]
    fn initial_state_is_ok() {
        let engine = engine();
        let state = engine.state();

        assert_eq!(state.metric, AlertMetric::Cpu);
        assert_eq!(state.level, AlertLevel::Ok);
        assert_eq!(state.current_value, None);
        assert_eq!(state.threshold, None);
        assert_eq!(state.window, Duration::seconds(WARNING_WINDOW_SECONDS));
        assert_eq!(state.active_since, None);
        assert_eq!(state.last_sample_at, None);
        assert_eq!(state.suggested_action, None);
    }

    #[test]
    fn invalid_rule_is_rejected() {
        let mut invalid = rule();
        invalid.suggested_action.clear();

        assert!(matches!(
            AlertEngine::new(invalid),
            Err(DomainError::InvalidAlertRule { .. })
        ));
    }

    #[test]
    fn warning_requires_the_full_sustained_window() {
        let mut engine = engine();

        assert_eq!(engine.evaluate(fresh(80.0, 0)).level, AlertLevel::Ok);
        assert_eq!(engine.evaluate(fresh(80.0, 179)).level, AlertLevel::Ok);

        let state = engine.evaluate(fresh(80.0, 180));
        assert_eq!(state.level, AlertLevel::Warning);
        assert_eq!(state.threshold, Some(75.0));
        assert_eq!(state.active_since, Some(at(180)));
        assert_eq!(state.suggested_action.as_deref(), Some("Revisar la carga."));
        assert_eq!(state.current_value, Some(80.0));
        assert_eq!(state.last_sample_at, Some(at(180)));
    }

    #[test]
    fn pending_window_resets_when_value_drops_below_threshold() {
        let mut engine = engine();

        engine.evaluate(fresh(80.0, 0));
        engine.evaluate(fresh(74.0, 60));
        assert_eq!(engine.evaluate(fresh(80.0, 120)).level, AlertLevel::Ok);
        assert_eq!(engine.evaluate(fresh(80.0, 299)).level, AlertLevel::Ok);
        assert_eq!(engine.evaluate(fresh(80.0, 300)).level, AlertLevel::Warning);
    }

    #[test]
    fn critical_window_from_ok_goes_directly_to_critical() {
        let mut engine = engine();

        assert_eq!(engine.evaluate(fresh(90.0, 0)).level, AlertLevel::Ok);
        assert_eq!(engine.evaluate(fresh(90.0, 179)).level, AlertLevel::Ok);

        let state = engine.evaluate(fresh(90.0, 180));
        assert_eq!(state.level, AlertLevel::Critical);
        assert_eq!(state.threshold, Some(90.0));
        assert_eq!(state.active_since, Some(at(180)));
    }

    #[test]
    fn critical_timer_survives_warning_activation() {
        let mut engine = engine();

        engine.evaluate(fresh(80.0, 0));
        engine.evaluate(fresh(95.0, 60));

        // The warning window completes while the critical window is still pending.
        let state = engine.evaluate(fresh(95.0, 180));
        assert_eq!(state.level, AlertLevel::Warning);
        assert_eq!(state.threshold, Some(75.0));

        // The critical window started at t=60s, so it completes at t=240s.
        let state = engine.evaluate(fresh(95.0, 240));
        assert_eq!(state.level, AlertLevel::Critical);
        assert_eq!(state.threshold, Some(90.0));
    }

    #[test]
    fn warning_stays_active_between_trigger_and_release_thresholds() {
        let mut engine = engine();
        enter_warning(&mut engine);

        let state = engine.evaluate(fresh(74.0, 240));
        assert_eq!(state.level, AlertLevel::Warning);
        assert_eq!(state.current_value, Some(74.0));
    }

    #[test]
    fn warning_clears_after_cooldown_below_release_threshold() {
        let mut engine = engine();
        enter_warning(&mut engine);

        engine.evaluate(fresh(70.0, 240));
        assert_eq!(engine.evaluate(fresh(70.0, 539)).level, AlertLevel::Warning);

        let state = engine.evaluate(fresh(70.0, 540));
        assert_eq!(state.level, AlertLevel::Ok);
        assert_eq!(state.threshold, None);
        assert_eq!(state.active_since, None);
        assert_eq!(state.suggested_action, None);
        assert_eq!(state.current_value, Some(70.0));
    }

    #[test]
    fn clear_timer_resets_when_value_rises_above_release_threshold() {
        let mut engine = engine();
        enter_warning(&mut engine);

        engine.evaluate(fresh(69.0, 240));
        engine.evaluate(fresh(71.0, 300));
        engine.evaluate(fresh(69.0, 360));

        assert_eq!(engine.evaluate(fresh(69.0, 659)).level, AlertLevel::Warning);
        assert_eq!(engine.evaluate(fresh(69.0, 660)).level, AlertLevel::Ok);
    }

    #[test]
    fn critical_downgrades_to_warning_after_cooldown() {
        let mut engine = engine();
        enter_critical(&mut engine);

        engine.evaluate(fresh(84.0, 240));
        assert_eq!(
            engine.evaluate(fresh(84.0, 539)).level,
            AlertLevel::Critical
        );

        let state = engine.evaluate(fresh(84.0, 540));
        assert_eq!(state.level, AlertLevel::Warning);
        assert_eq!(state.threshold, Some(75.0));
        assert_eq!(state.active_since, Some(at(540)));
    }

    #[test]
    fn critical_clears_directly_when_value_is_below_warning_release_threshold() {
        let mut engine = engine();
        enter_critical(&mut engine);

        engine.evaluate(fresh(69.0, 240));
        assert_eq!(
            engine.evaluate(fresh(69.0, 539)).level,
            AlertLevel::Critical
        );

        let state = engine.evaluate(fresh(69.0, 540));
        assert_eq!(state.level, AlertLevel::Ok);
        assert_eq!(state.threshold, None);
        assert_eq!(state.active_since, None);
        assert_eq!(state.suggested_action, None);
        assert_eq!(state.current_value, Some(69.0));
    }

    #[test]
    fn stale_samples_preserve_active_alert_and_reset_timers() {
        let mut engine = engine();
        enter_warning(&mut engine);

        engine.evaluate(fresh(69.0, 240));
        let state = engine.evaluate(MetricObservation::stale(Some(69.0), at(300)));
        assert_eq!(state.level, AlertLevel::Warning);
        assert_eq!(state.current_value, Some(69.0));
        assert_eq!(state.last_sample_at, Some(at(240)));

        // If Stale had not reset the clear timer, the alert would clear at t=540s.
        engine.evaluate(fresh(69.0, 360));
        assert_eq!(engine.evaluate(fresh(69.0, 540)).level, AlertLevel::Warning);
        assert_eq!(engine.evaluate(fresh(69.0, 659)).level, AlertLevel::Warning);
        assert_eq!(engine.evaluate(fresh(69.0, 660)).level, AlertLevel::Ok);
    }

    #[test]
    fn unavailable_samples_prevent_activation_and_reset_timers() {
        let mut engine = engine();

        engine.evaluate(fresh(80.0, 0));
        let state = engine.evaluate(MetricObservation::unavailable(at(100)));
        assert_eq!(state.level, AlertLevel::Ok);

        // A new sustained window starts at t=280s.
        assert_eq!(engine.evaluate(fresh(80.0, 280)).level, AlertLevel::Ok);
        assert_eq!(engine.evaluate(fresh(80.0, 459)).level, AlertLevel::Ok);
        assert_eq!(engine.evaluate(fresh(80.0, 460)).level, AlertLevel::Warning);
    }

    #[test]
    fn invalid_or_missing_fresh_values_are_treated_as_not_fresh() {
        let mut engine = engine();

        engine.evaluate(fresh(80.0, 0));
        let state = engine.evaluate(MetricObservation::fresh(None, at(100)));
        assert_eq!(state.level, AlertLevel::Ok);

        // A new window starts at t=280s; a previously pending alert must not activate.
        assert_eq!(engine.evaluate(fresh(101.0, 280)).level, AlertLevel::Ok);
        assert_eq!(engine.evaluate(fresh(80.0, 281)).level, AlertLevel::Ok);
        assert_eq!(engine.evaluate(fresh(80.0, 460)).level, AlertLevel::Ok);
        assert_eq!(engine.evaluate(fresh(80.0, 461)).level, AlertLevel::Warning);
    }

    #[test]
    fn exact_threshold_values_are_inclusive() {
        let mut engine = engine();

        engine.evaluate(fresh(75.0, 0));
        assert_eq!(engine.evaluate(fresh(75.0, 180)).level, AlertLevel::Warning);

        engine.evaluate(fresh(70.0, 240));
        assert_eq!(engine.evaluate(fresh(70.0, 540)).level, AlertLevel::Ok);
    }

    #[test]
    fn stale_value_is_ignored_even_when_it_would_clear_the_alert() {
        let mut engine = engine();
        enter_warning(&mut engine);

        let state = engine.evaluate(MetricObservation::stale(Some(10.0), at(240)));
        assert_eq!(state.level, AlertLevel::Warning);
        assert_eq!(state.current_value, Some(80.0));

        // Stale timestamps are not used as samples for the cooldown timers.
        let state = engine.evaluate(MetricObservation::stale(Some(10.0), at(1000)));
        assert_eq!(state.level, AlertLevel::Warning);
    }

    #[test]
    fn observed_staleness_is_propagated_by_observation_constructors() {
        let stale = MetricObservation::stale(Some(80.0), at(0));
        assert_eq!(stale.staleness, Staleness::Stale);

        let unavailable = MetricObservation::unavailable(at(0));
        assert_eq!(unavailable.staleness, Staleness::Unavailable);
        assert_eq!(unavailable.value, None);
    }
}
