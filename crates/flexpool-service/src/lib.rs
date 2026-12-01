//! flexpool daemon shell.
//!
//! What every flexpool daemon shares: a schema-driven configuration that reports every problem
//! at once and the source of every value ([`config`]), logging ([`telemetry`]), RFC 9457 problem
//! documents with a closed set of codes ([`problem`]), and an HTTP server with hard limits and
//! graceful shutdown ([`http`]), and W3C Trace Context on every request ([`trace`]).

#![forbid(unsafe_code)]

pub mod auth;
pub mod config;
pub mod http;
pub mod metrics;
pub mod problem;
pub mod telemetry;
pub mod trace;
