//! Venue, environment and execution ownership identity.
//!
//! A whole scope is required when comparing order identities.
//! An internal client ID alone does not identify an order
//! at a venue.

use std::error::Error;
use std::fmt;

use crate::{ClientOrderId, ValidationError, validate_identifier};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VenueId {
    CoinbaseSpot,
    Planck,
}

impl VenueId {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CoinbaseSpot => "coinbase-spot",
            Self::Planck => "planck",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExecutionEnvironment {
    OfflineSimulation,
    Paper,
    Live,
}

impl ExecutionEnvironment {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OfflineSimulation => "offline-simulation",
            Self::Paper => "paper",
            Self::Live => "live",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopeError {
    UnsupportedEnvironment {
        venue: VenueId,
        environment: ExecutionEnvironment,
    },
    InvalidIdentifier(ValidationError),
}

impl fmt::Display for ScopeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedEnvironment { venue, environment } => {
                write!(
                    f,
                    "unsupported venue/environment: {}/{}",
                    venue.as_str(),
                    environment.as_str()
                )
            }

            Self::InvalidIdentifier(error) => {
                write!(f, "{error}")
            }
        }
    }
}

impl Error for ScopeError {}

/// Stable logical ownership scope.
///
/// This does not identify an individual TCP connection
/// or venue report epoch.
///
/// Instance and account IDs are configured nonsecret
/// identifiers.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExecutionScope {
    venue: VenueId,
    environment: ExecutionEnvironment,
    instance_id: String,
    account_id: String,
    portfolio_id: String,
}

impl ExecutionScope {
    pub fn new(
        venue: VenueId,
        environment: ExecutionEnvironment,
        instance_id: impl Into<String>,
        account_id: impl Into<String>,
        portfolio_id: impl Into<String>,
    ) -> Result<Self, ScopeError> {
        if !matches!(
            (venue, environment),
            (_, ExecutionEnvironment::OfflineSimulation)
                | (VenueId::Planck, ExecutionEnvironment::Paper)
                | (VenueId::CoinbaseSpot, ExecutionEnvironment::Live)
        ) {
            return Err(ScopeError::UnsupportedEnvironment { venue, environment });
        }

        let instance_id = instance_id.into();
        let account_id = account_id.into();
        let portfolio_id = portfolio_id.into();

        for (value, field) in [
            (&instance_id, "venue_instance_id"),
            (&account_id, "account_id"),
            (&portfolio_id, "portfolio_id"),
        ] {
            validate_identifier(value, field, 128).map_err(ScopeError::InvalidIdentifier)?;
        }

        Ok(Self {
            venue,
            environment,
            instance_id,
            account_id,
            portfolio_id,
        })
    }

    pub const fn venue(&self) -> VenueId {
        self.venue
    }

    pub const fn environment(&self) -> ExecutionEnvironment {
        self.environment
    }

    pub fn instance_id(&self) -> &str {
        &self.instance_id
    }

    pub fn account_id(&self) -> &str {
        &self.account_id
    }

    pub fn portfolio_id(&self) -> &str {
        &self.portfolio_id
    }
}

/// Composite key for one logical order.
///
/// Equality includes all scope fields.
///
/// Durable key encodings and migrations are separate work.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScopedClientOrderId {
    scope: ExecutionScope,
    client_order_id: ClientOrderId,
}

impl ScopedClientOrderId {
    pub fn new(scope: ExecutionScope, client_order_id: ClientOrderId) -> Self {
        Self {
            scope,
            client_order_id,
        }
    }

    pub fn scope(&self) -> &ExecutionScope {
        &self.scope
    }

    pub fn client_order_id(&self) -> &ClientOrderId {
        &self.client_order_id
    }
}
