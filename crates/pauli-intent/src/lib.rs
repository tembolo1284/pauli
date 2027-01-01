//! Trading intent, preparation and read-only preview evidence.
//!
//! This crate does not submit orders or coordinate multiple legs.
//! Risk approval authentication and balance reservations remain separate.

pub mod approval;
pub mod budget;
pub mod collection;
pub mod context;
pub mod decimal;
pub mod eth_preview;
pub mod evidence;
pub mod identity;
pub mod intent;
pub mod ioc_preview;
pub mod market;
pub mod market_preview;
pub mod passive_preview;
pub mod preflight;
pub mod preparation;
pub mod preview_intent;
pub mod sell_preview;
pub mod spot_contract;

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
