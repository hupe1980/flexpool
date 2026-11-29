//! Connection state and the hub that owns the live store.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use flexpool_core::AssetId;
use flexpool_telemetry::{Flags, Quantity, Store};
use serde::Serialize;

/// The last errors kept per connection.
pub const MAX_ERRORS: usize = 10;

/// Seconds since the Unix epoch, from the wall clock.
#[must_use]
pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// How a connection reaches its assets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    /// SunSpec over Modbus TCP.
    SunSpec,
    /// IEC 60870-5-104.
    Iec104,
    /// The sandbox simulator.
    Simulator,
}

/// Where a connection stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Trying to connect.
    Connecting,
    /// Connected and reading.
    Connected,
    /// Lost; waiting to try again.
    Down,
}

/// One remembered error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ErrorEntry {
    /// Sequence number within the connection (a stable key).
    pub seq: u64,
    /// When, Unix seconds.
    pub at: i64,
    /// What happened, in plain language.
    pub message: String,
}

/// A connection as the operator sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConnectionStatus {
    /// Connection id from the edge file.
    pub id: String,
    /// Protocol.
    pub protocol: Protocol,
    /// Address as declared.
    pub address: String,
    /// The assets it serves.
    pub assets: Vec<AssetId>,
    /// State.
    pub state: State,
    /// Since when, Unix seconds.
    pub since: i64,
    /// The last value received, Unix seconds.
    pub last_message: Option<i64>,
    /// Values delivered.
    pub values: u64,
    /// Values for addresses the edge file does not declare (dropped).
    pub undeclared: u64,
    /// Connection attempts.
    pub attempts: u64,
    /// The last errors, newest last.
    pub errors: VecDeque<ErrorEntry>,
    /// Errors seen in total.
    pub error_count: u64,
}

/// The live store and every connection's state, shared by the sessions and the API.
#[derive(Debug, Default)]
pub struct Hub {
    store: Mutex<Store>,
    connections: Mutex<BTreeMap<String, ConnectionStatus>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panicking session must not take the API down with it.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Hub {
    /// A hub over `store`.
    #[must_use]
    pub fn new(store: Store) -> Arc<Self> {
        Arc::new(Self {
            store: Mutex::new(store),
            connections: Mutex::new(BTreeMap::new()),
        })
    }

    /// Declares a connection.
    pub fn register(&self, id: &str, protocol: Protocol, address: &str, assets: Vec<AssetId>) {
        lock(&self.connections).insert(
            id.to_owned(),
            ConnectionStatus {
                id: id.to_owned(),
                protocol,
                address: address.to_owned(),
                assets,
                state: State::Connecting,
                since: unix_now(),
                last_message: None,
                values: 0,
                undeclared: 0,
                attempts: 0,
                errors: VecDeque::new(),
                error_count: 0,
            },
        );
    }

    fn with(&self, id: &str, f: impl FnOnce(&mut ConnectionStatus)) {
        if let Some(c) = lock(&self.connections).get_mut(id) {
            f(c);
        }
    }

    /// A connection attempt starts.
    pub fn connecting(&self, id: &str) {
        self.with(id, |c| {
            c.attempts += 1;
            if c.state != State::Down {
                c.state = State::Connecting;
                c.since = unix_now();
            }
        });
    }

    /// The connection is up.
    pub fn connected(&self, id: &str) {
        self.with(id, |c| {
            c.state = State::Connected;
            c.since = unix_now();
        });
    }

    /// The connection is lost: its assets go offline (once, at the moment of loss).
    pub fn down(&self, id: &str, reason: &str) {
        let now = unix_now();
        let mut assets = Vec::new();
        self.with(id, |c| {
            if c.state != State::Down {
                c.state = State::Down;
                c.since = now;
                assets.clone_from(&c.assets);
            }
        });
        self.error(id, reason);
        let mut store = lock(&self.store);
        for a in &assets {
            store.set_offline(a, Some(now));
        }
    }

    /// Remembers an error (the last [`MAX_ERRORS`]).
    pub fn error(&self, id: &str, message: &str) {
        tracing::warn!(connection = id, "{message}");
        self.with(id, |c| {
            if c.errors.len() >= MAX_ERRORS {
                c.errors.pop_front();
            }
            c.error_count += 1;
            c.errors.push_back(ErrorEntry {
                seq: c.error_count,
                at: unix_now(),
                message: message.to_owned(),
            });
        });
    }

    /// A value for `asset`, received now.
    pub fn value(&self, id: &str, asset: &AssetId, quantity: Quantity, value: f64, flags: Flags) {
        let now = unix_now();
        let pushed = lock(&self.store).push(asset, quantity, value, now, flags);
        if pushed == flexpool_telemetry::Pushed::Reset {
            self.error(
                id,
                "the clock stepped back: the asset's recent values were restarted",
            );
        }
        self.with(id, |c| {
            c.last_message = Some(now);
            match pushed {
                flexpool_telemetry::Pushed::Stored | flexpool_telemetry::Pushed::Reset => {
                    c.values += 1
                }
                flexpool_telemetry::Pushed::Undeclared => c.undeclared += 1,
                flexpool_telemetry::Pushed::Dropped => {}
            }
        });
    }

    /// A value for an address the edge file does not declare: counted and dropped.
    pub fn undeclared(&self, id: &str) {
        self.with(id, |c| c.undeclared += 1);
    }

    /// Every connection, by id.
    #[must_use]
    pub fn connections(&self) -> Vec<ConnectionStatus> {
        lock(&self.connections).values().cloned().collect()
    }

    /// Reads the store.
    pub fn read<R>(&self, f: impl FnOnce(&Store) -> R) -> R {
        f(&lock(&self.store))
    }
}
