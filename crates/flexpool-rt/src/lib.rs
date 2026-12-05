//! flexpool's real-time plane, sans I/O.
//!
//! - [`plan`]: the plan as the core receives it and its check against the core's own limits.
//! - [`controller`]: one step per second for every reserve group — TSO target, ramp to 0 on a lost
//!   setpoint, manual setpoint, split with backup, PQ tolerance and quarter verdicts.
//! - [`report`]: what the core writes out, and the signature header both directions carry.
//! - [`plant`] and [`trace`]: the sandbox's batteries and the TSO's setpoint, from a seed.
//!
//! Time, measurements, targets and plans are inputs; setpoints, rows and facts are outputs.

#![forbid(unsafe_code)]

pub mod controller;
pub mod plan;
pub mod plant;
pub mod report;
pub mod trace;

pub use controller::{
    Band, Controller, Event, MAX_TIMEOUT_S, Manual, ManualRefusal, Measured, Mode, QuarterVerdict,
    Row, Step, Tolerance,
};
pub use plan::{
    Accepted, BatteryDef, BatteryPlan, GroupDef, GroupPlan, Held, Plan, QUARTER_S, Quarter,
    Refusal, Verdict, check, digest, parse,
};
pub use plant::{Plant, SimBattery};
pub use report::{
    GroupReport, PLAN_CONTEXT, PlanRef, REPORT_CONTEXT, Report, ReportEvent, SIGNATURE_HEADER,
    Second, from_hex, to_hex,
};
pub use trace::{Gap, Trace};
