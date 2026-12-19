//! Venue-independent preparation contract for the first paper slice.
//!
//! New contract only: neither the current Coinbase send permits nor
//! their persisted formats are changed.
//!
//! No network mutation API exists here.
//!
//! The profiles below are admitted instruction subsets, not claims
//! that their adapters are implemented or connected.

use std::error::Error;
use std::fmt;
use std::num::NonZeroU64;

use pauli_core::instrument::{InstrumentError, InstrumentSpec};

use pauli_core::venue::{ExecutionScope, ScopedClientOrderId, VenueId};

use pauli_core::{ClientOrderId, NewOrder, OrderKind, Side, TimeInForce};

/// Explicit destination product mapping.
///
/// Planck uses a numerical symbol identifier rather than
/// a Coinbase-style product string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VenueProduct {
    CoinbaseSpot(String),
    PlanckSymbol(u16),
}

/// Client identifier carried by the destination protocol.
///
/// Planck requires a positive, monotonically increasing
/// numerical client order ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VenueClientOrderId {
    Coinbase(ClientOrderId),
    Planck(NonZeroU64),
}

/// Recovery mechanism exposed by the destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryProtocol {
    ClientIdHistory,
    SessionReportReplay,
}

/// Structural destination capabilities.
///
/// These are not assertions about current connectivity,
/// account eligibility or execution readiness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VenueCapabilities {
    pub recovery: RecoveryProtocol,
    pub supports_cancel_by_venue_id: bool,
    pub supports_post_only: bool,
}

impl VenueCapabilities {
    pub const fn for_venue(venue: VenueId) -> Self {
        match venue {
            VenueId::CoinbaseSpot => Self {
                recovery: RecoveryProtocol::ClientIdHistory,
                supports_cancel_by_venue_id: true,
                supports_post_only: true,
            },

            VenueId::Planck => Self {
                recovery: RecoveryProtocol::SessionReportReplay,
                supports_cancel_by_venue_id: true,
                supports_post_only: false,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VenueError {
    ScopeMismatch,
    Instrument(InstrumentError),
    MappingMismatch,
    UnsupportedInstruction,
    QuantityOutOfRange,
    PriceOutOfRange,
    Adapter(String),
}

impl fmt::Display for VenueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ScopeMismatch => f.write_str("execution scope differs from adapter"),

            Self::Instrument(error) => {
                write!(f, "instrument validation: {error}")
            }

            Self::MappingMismatch => f.write_str("venue product or client ID mapping mismatch"),

            Self::UnsupportedInstruction => {
                f.write_str("instruction is outside the venue pilot subset")
            }

            Self::QuantityOutOfRange => f.write_str("quantity exceeds venue representation"),

            Self::PriceOutOfRange => f.write_str("price exceeds venue representation"),

            Self::Adapter(error) => {
                write!(f, "adapter preparation: {error}")
            }
        }
    }
}

impl Error for VenueError {}

/// An immutable structural order and its configured
/// destination mapping.
///
/// Constructing this value is NOT a risk approval or a
/// send permit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VenueOrder {
    key: ScopedClientOrderId,
    order: NewOrder,
    instrument: InstrumentSpec,
    spec_version: NonZeroU64,
    product: VenueProduct,
    wire_client_id: VenueClientOrderId,
    post_only: bool,
}

impl VenueOrder {
    pub fn new(
        scope: ExecutionScope,
        order: NewOrder,
        instrument: InstrumentSpec,
        spec_version: NonZeroU64,
        product: VenueProduct,
        wire_client_id: VenueClientOrderId,
        post_only: bool,
    ) -> Result<Self, VenueError> {
        let key = ScopedClientOrderId::new(scope, order.client_order_id().clone());

        let request = Self {
            key,
            order,
            instrument,
            spec_version,
            product,
            wire_client_id,
            post_only,
        };

        request.validate_for(request.key.scope())?;

        Ok(request)
    }

    pub fn key(&self) -> &ScopedClientOrderId {
        &self.key
    }

    pub fn scope(&self) -> &ExecutionScope {
        self.key.scope()
    }

    pub fn order(&self) -> &NewOrder {
        &self.order
    }

    pub fn instrument(&self) -> &InstrumentSpec {
        &self.instrument
    }

    pub const fn spec_version(&self) -> NonZeroU64 {
        self.spec_version
    }

    pub fn product(&self) -> &VenueProduct {
        &self.product
    }

    pub fn wire_client_id(&self) -> &VenueClientOrderId {
        &self.wire_client_id
    }

    pub const fn post_only(&self) -> bool {
        self.post_only
    }

    pub fn validate_for(&self, expected: &ExecutionScope) -> Result<(), VenueError> {
        if self.scope() != expected {
            return Err(VenueError::ScopeMismatch);
        }

        self.instrument
            .validate_order(&self.order)
            .map_err(VenueError::Instrument)?;

        let price = match self.order.kind() {
            OrderKind::Limit { price } => price,

            OrderKind::Market => {
                return Err(VenueError::UnsupportedInstruction);
            }
        };

        match (expected.venue(), &self.product, &self.wire_client_id) {
            (
                VenueId::CoinbaseSpot,
                VenueProduct::CoinbaseSpot(product),
                VenueClientOrderId::Coinbase(id),
            ) => {
                if product.as_str() != self.instrument.destination_symbol()
                    || id != self.order.client_order_id()
                {
                    return Err(VenueError::MappingMismatch);
                }

                // Preserve the existing supervised
                // Coinbase pilot subset.
                if !matches!(product.as_str(), "BTC-USD" | "ETH-USD" | "SOL-USD")
                    || self.order.side() != Side::Buy
                    || self.order.time_in_force() != TimeInForce::GoodTillCancelled
                    || !self.post_only
                {
                    return Err(VenueError::UnsupportedInstruction);
                }
            }

            (VenueId::Planck, VenueProduct::PlanckSymbol(_), VenueClientOrderId::Planck(_)) => {
                // Planck v4 has no post-only flag or GTC.
                //
                // Its Day limit can rest following a
                // partial fill.
                //
                // IOC/FOK are intentionally deferred
                // for this initial integration slice.
                if self.order.time_in_force() != TimeInForce::Day || self.post_only {
                    return Err(VenueError::UnsupportedInstruction);
                }

                // Configured Pauli lot and tick units
                // must equal the corresponding Planck
                // quantity and price units.
                //
                // Mapping verification against the
                // actual symbol configuration and
                // price band is the concrete adapter's job.
                u32::try_from(self.order.quantity().lots())
                    .map_err(|_| VenueError::QuantityOutOfRange)?;

                i32::try_from(price.ticks()).map_err(|_| VenueError::PriceOutOfRange)?;
            }

            _ => {
                return Err(VenueError::MappingMismatch);
            }
        }

        Ok(())
    }
}

/// Pure encoding boundary.
///
/// Implementations must not transmit, allocate a new wire
/// ID, create a claim, or perform other external side
/// effects.
///
/// Actual submission, cancellation and replay interfaces
/// follow their concrete venue protocols and require
/// separate durable authorization.
pub trait VenueAdapter {
    type EncodedOrder;

    fn scope(&self) -> &ExecutionScope;

    fn encode_order(&self, request: &VenueOrder) -> Result<Self::EncodedOrder, VenueError>;
}

/// Validate the complete scope and structural instruction
/// before invoking destination-specific encoding.
pub fn prepare_checked<A: VenueAdapter>(
    adapter: &A,
    request: &VenueOrder,
) -> Result<A::EncodedOrder, VenueError> {
    request.validate_for(adapter.scope())?;

    adapter.encode_order(request)
}
