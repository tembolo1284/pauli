//! Coinbase API key permission inspection.
//!
//! Trading credentials must possess View and Trade permissions,
//! without Transfer permission.
//!
//! View-only credentials must possess View permission and must
//! not possess Trade or Transfer permissions.
//!
//! Both credential classes require a portfolio identity.

use serde::Deserialize;

use super::endpoints::PERMISSIONS;
use super::session::TradingSession;

use crate::{SubmitError, failure};

/// Permission and portfolio identity reported by Coinbase.
///
/// This structure contains no credential secrets or authentication
/// tokens.
#[derive(Debug, Clone, Deserialize)]
pub struct TradingKeyInfo {
    pub can_view: bool,
    pub can_trade: bool,
    pub can_transfer: bool,
    pub portfolio_uuid: String,
}

impl TradingKeyInfo {
    /// Validate the permission requirements for supervised
    /// trading credentials.
    ///
    /// Transfer permission is deliberately forbidden.
    pub fn validate(&self) -> Result<(), SubmitError> {
        if !self.can_view
            || !self.can_trade
            || self.can_transfer
        {
            return Err(failure(
                "trading key must have View and Trade, without Transfer",
            ));
        }

        if self.portfolio_uuid.is_empty() {
            return Err(failure(
                "trading key lacks portfolio identity",
            ));
        }

        Ok(())
    }

    /// Validate the requirements for a View-only session.
    pub(super) fn validate_read_only(
        &self,
    ) -> Result<(), SubmitError> {
        if !self.can_view
            || self.can_trade
            || self.can_transfer
            || self.portfolio_uuid.is_empty()
        {
            return Err(failure(
                "expected a portfolio-scoped View-only key",
            ));
        }

        Ok(())
    }
}

impl TradingSession {
    /// Query current permissions and validate them against the
    /// credential class selected when the session was created.
    ///
    /// This is a read-only operation.
    ///
    /// The returned portfolio identity must still be compared
    /// with the execution plan by the calling orchestration layer.
    pub(crate) fn permissions(
        &self,
    ) -> Result<TradingKeyInfo, SubmitError> {
        let info: TradingKeyInfo =
            self.get(PERMISSIONS, &[])?;

        if self.is_read_only() {
            info.validate_read_only()?;
        } else {
            info.validate()?;
        }

        Ok(info)
    }
}
