//! The Open Utility Stack's documents as flexpool speaks them in the aggregator role: the
//! flexibility market (`flex-*@1`) and `erasure@1`. They live in flexpoold because no crate
//! flexpool might publish may know the stack (umbrella D-018). The modules return documents;
//! the event catalogue ([`crate::events`]) builds the envelopes.

pub mod erasure;
pub mod flex;
pub mod profile;

#[cfg(test)]
pub(crate) mod tests;
