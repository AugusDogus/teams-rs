//! When something given for a time runs out.

use std::time::{Duration, Instant, SystemTime};

/// The end of a time given, on two clocks. [`Instant`] stands still while a
/// Linux or macOS machine sleeps, so by it alone a token that ran out in the
/// night looks good for as long as it had left when the lid closed. The
/// wall's clock goes on through sleep, but can be set back.
#[derive(Clone, Copy, Debug)]
pub struct Expiry {
    awake: Instant,
    wall: SystemTime,
}

impl Expiry {
    pub fn after(lasts: Duration) -> Expiry {
        Expiry { awake: Instant::now() + lasts, wall: SystemTime::now() + lasts }
    }

    /// Whether more than `margin` is left, by both clocks.
    pub fn outlasts(&self, margin: Duration) -> bool {
        self.awake > Instant::now() + margin && self.wall > SystemTime::now() + margin
    }

    /// This, after the machine slept `slept`: the wall's clock alone went on.
    #[cfg(test)]
    pub(crate) fn slept(self, slept: Duration) -> Expiry {
        Expiry { wall: self.wall - slept, ..self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_asleep_counts() {
        let hour = Expiry::after(Duration::from_secs(3600));
        assert!(hour.outlasts(Duration::from_secs(60)));
        assert!(!hour.outlasts(Duration::from_secs(3600)));
        assert!(hour.slept(Duration::from_secs(1800)).outlasts(Duration::from_secs(60)));
        assert!(!hour.slept(Duration::from_secs(8 * 3600)).outlasts(Duration::ZERO));
    }
}
