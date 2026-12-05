//! flexpool replay: the sandbox and the test oracle.
//!
//! - [`series`] — bitemporal observations read through a [`series::View`] fixed to a decision
//!   instant; reading what was not yet known is an error, never a silent wrong answer.
//! - [`synthetic`] — a deterministic, plausible German day-ahead day from a seed.
//! - [`import`] — strict CSV import of a real day's prices.
//! - [`scenario`] — the one file that drives the demo, tests and bug reports.
//! - [`clock`] — a forward-only test clock that jumps between the gates the rules define.
//! - [`replay`] — all of it together for one scenario day.
//!
//! No I/O and no real clock: callers read files and pass text; time is the test clock.

#![forbid(unsafe_code)]

pub mod clock;
pub mod import;
pub mod replay;
pub mod scenario;
pub mod series;
pub mod synthetic;

pub use clock::{Clock, ClockError, Event, EventKind};
pub use replay::{Replay, ReplayError};
pub use scenario::{Dso, MarketSource, Scenario, ScenarioProblem, TsoGap};
pub use series::{LookAhead, Observation, Series, View};
