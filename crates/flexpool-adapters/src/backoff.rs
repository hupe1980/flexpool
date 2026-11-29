//! Reconnect backoff (SR-004): 1 s doubling to 60 s, ±20 % jitter, per connection.

use std::time::Duration;

/// The first delay.
pub const FIRST: Duration = Duration::from_secs(1);
/// The ceiling.
pub const CEILING: Duration = Duration::from_secs(60);
/// A connection that stayed up this long starts again from [`FIRST`].
pub const HEALTHY: Duration = Duration::from_secs(60);

/// Exponential backoff with jitter, seeded per connection so devices never reconnect in lockstep.
#[derive(Debug, Clone)]
pub struct Backoff {
    next: Duration,
    state: u64,
}

impl Backoff {
    /// A backoff for the connection `id`.
    #[must_use]
    pub fn new(id: &str) -> Self {
        let seed = id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
        Self {
            next: FIRST,
            state: seed,
        }
    }

    /// The delay before the next attempt; doubles up to the ceiling.
    pub fn next_delay(&mut self) -> Duration {
        let base = self.next;
        self.next = (base * 2).min(CEILING);
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        #[expect(
            clippy::cast_precision_loss,
            reason = "a jitter fraction needs no more than 53 bits"
        )]
        let unit = (z >> 11) as f64 / (1_u64 << 53) as f64;
        base.mul_f64(0.8 + 0.4 * unit)
    }

    /// Starts again from the first delay (after a healthy connection).
    pub const fn reset(&mut self) {
        self.next = FIRST;
    }
}
