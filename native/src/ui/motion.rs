use std::time::{Duration, Instant};

pub(super) struct Transition {
    from: f64,
    to: f64,
    started: Instant,
    duration: Duration,
}

impl Transition {
    pub fn new(from: f64, to: f64, now: Instant, millis: u64) -> Self {
        Self {
            from,
            to,
            started: now,
            duration: Duration::from_millis(millis),
        }
    }

    pub fn value(&self, now: Instant) -> f64 {
        let t =
            (now.duration_since(self.started).as_secs_f64() / self.duration.as_secs_f64()).min(1.0);
        self.from + (self.to - self.from) * (1.0 - (1.0 - t).powi(3))
    }

    pub fn active(&self, now: Instant) -> bool {
        now.duration_since(self.started) < self.duration
    }

    pub fn destination(&self) -> f64 {
        self.to
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_transition_resumes_at_the_visible_position() {
        let start = Instant::now();
        let opening = Transition::new(0.0, 1.0, start, 220);
        let reversal = start + Duration::from_millis(70);
        let visible = opening.value(reversal);
        let closing = Transition::new(visible, 0.0, reversal, 150);
        assert!(visible > 0.0 && visible < 1.0);
        assert_eq!(closing.value(reversal), visible);
        assert!(closing.value(reversal + Duration::from_millis(70)) < visible);
        let end = reversal + Duration::from_millis(150);
        assert_eq!(closing.value(end), 0.0);
        assert!(!closing.active(end));
    }
}
