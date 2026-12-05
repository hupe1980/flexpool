//! The combined operating test: R, A⁺, R, A⁺, R, A⁻, R, A⁻, R (PQ conditions 2.3).

use serde::Serialize;

/// A reservation phase (setpoint 0) or an activation phase (setpoint ± the claimed power).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PhaseKind {
    /// Reserve held, nothing activated.
    Reservation,
    /// The claimed power activated.
    Activation,
}

/// One phase of the programme.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Phase {
    /// 0–8.
    pub index: usize,
    /// What it is.
    pub kind: PhaseKind,
    /// +1 positive (injection), −1 negative, 0 reservation.
    pub direction: i8,
    /// Start, Unix seconds: the setpoint change.
    pub start: i64,
    /// End, Unix seconds (exclusive).
    pub end: i64,
    /// The setpoint, kW: the claimed power times the direction.
    pub setpoint_kw: f64,
}

const DIRECTIONS: [i8; 9] = [0, 1, 0, 1, 0, -1, 0, -1, 0];

/// The nine phases of `phase_s` seconds from `start` for `claimed_kw`. Positive and negative are
/// combined: the middle reservation closes the positive test and opens the negative one.
#[must_use]
pub fn programme(claimed_kw: f64, start: i64, phase_s: i64) -> Vec<Phase> {
    DIRECTIONS
        .iter()
        .enumerate()
        .map(|(index, &direction)| {
            let from = start + phase_s * index as i64;
            Phase {
                index,
                kind: if direction == 0 {
                    PhaseKind::Reservation
                } else {
                    PhaseKind::Activation
                },
                direction,
                start: from,
                end: from + phase_s,
                setpoint_kw: claimed_kw * f64::from(direction),
            }
        })
        .collect()
}

/// The phases of one direction: three reservations around two activations.
#[must_use]
pub(crate) const fn of_direction(direction: i8) -> [usize; 5] {
    if direction > 0 {
        [0, 1, 2, 3, 4]
    } else {
        [4, 5, 6, 7, 8]
    }
}
