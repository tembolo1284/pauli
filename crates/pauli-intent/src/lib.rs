//! Trading intent and order preparation.
//!
//! Live collection provides read-only Coinbase observations.
//! Risk approval authentication and external submission remain separate.
//!
//! This crate does not submit orders or coordinate multiple legs.

pub mod approval;
pub mod collection;
pub mod context;
pub mod decimal;
pub mod identity;
pub mod intent;
pub mod preflight;
pub mod preparation;

use std::error::Error;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntentError(String);

impl fmt::Display for IntentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for IntentError {}

pub(crate) fn failure(message: impl Into<String>) -> IntentError {
    IntentError(message.into())
}
