//! Restricted Coinbase execution transport.
//!
//! The transport is divided into independent responsibilities:
//!
//! - Credential loading and validation.
//! - Ed25519 request signing.
//! - Endpoint authorization.
//! - Venue permission validation.
//! - Restricted HTTP request handling.
//! - Conservative order-history inspection.
//! - Order-specific transport operations.
//!
//! Durable execution approval, admission, submission claims,
//! cancellation intent and reconciliation remain the
//! responsibility of the surrounding orchestration layers.

mod credentials;
mod endpoints;
mod history;
mod orders;
mod permissions;
mod session;
mod signing;

#[cfg(test)]
mod tests;

pub use permissions::TradingKeyInfo;

pub(crate) use session::TradingSession;
