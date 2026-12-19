//! Destination-independent order types for Pauli.
//!
//! Quantities are integer lots and prices are integer ticks.
//! Instrument metadata must define their economic meaning.
//!
//! These types validate order structure. They do not establish risk
//! approval, destination support or permission to submit an order.

use std::error::Error;
use std::fmt;
use std::num::NonZeroU64;

pub mod codec;
pub mod coordinator;
pub mod execution;
pub mod instrument;
pub mod journal;
pub mod lifecycle;
pub mod manager;
pub mod replay;
pub mod venue;

/// Maximum length of an internal client order identifier.
///
/// Destination adapters may impose stricter requirements.
pub const MAX_CLIENT_ORDER_ID_LEN: usize = 64;

/// Maximum length of an internal canonical instrument identifier.
pub const MAX_INSTRUMENT_ID_LEN: usize = 128;

/// A structural validation failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationError {
    EmptyIdentifier {
        field: &'static str,
    },
    IdentifierTooLong {
        field: &'static str,
        max: usize,
        actual: usize,
    },
    InvalidIdentifierCharacter {
        field: &'static str,
        index: usize,
    },
    ZeroQuantity,
    ZeroPrice,
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyIdentifier { field } => {
                write!(f, "{field} must not be empty")
            }

            Self::IdentifierTooLong { field, max, actual } => {
                write!(f, "{field} exceeds its maximum length: {actual} > {max}")
            }

            Self::InvalidIdentifierCharacter { field, index } => {
                write!(f, "{field} contains an invalid byte at index {index}")
            }

            Self::ZeroQuantity => {
                write!(f, "quantity must be greater than zero")
            }

            Self::ZeroPrice => {
                write!(f, "limit price must be greater than zero")
            }
        }
    }
}

impl Error for ValidationError {}

fn validate_identifier(
    value: &str,
    field: &'static str,
    max_len: usize,
) -> Result<(), ValidationError> {
    if value.is_empty() {
        return Err(ValidationError::EmptyIdentifier { field });
    }

    if value.len() > max_len {
        return Err(ValidationError::IdentifierTooLong {
            field,
            max: max_len,
            actual: value.len(),
        });
    }

    for (index, byte) in value.bytes().enumerate() {
        let allowed = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':');

        if !allowed {
            return Err(ValidationError::InvalidIdentifierCharacter { field, index });
        }
    }

    Ok(())
}

/// Stable identifier for one logical order.
///
/// The order manager must enforce uniqueness and persistence.
/// Destination-specific identifier mapping belongs in adapters.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClientOrderId(String);

impl ClientOrderId {
    pub fn new(value: impl Into<String>) -> Result<Self, ValidationError> {
        let value = value.into();

        validate_identifier(&value, "client_order_id", MAX_CLIENT_ORDER_ID_LEN)?;

        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ClientOrderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Internal canonical instrument key.
///
/// This key requires an explicit mapping to each destination's
/// instrument representation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InstrumentId(String);

impl InstrumentId {
    pub fn new(value: impl Into<String>) -> Result<Self, ValidationError> {
        let value = value.into();

        validate_identifier(&value, "instrument_id", MAX_INSTRUMENT_ID_LEN)?;

        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for InstrumentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Positive order quantity measured in instrument-defined lots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Quantity(NonZeroU64);

impl Quantity {
    pub fn new(lots: u64) -> Result<Self, ValidationError> {
        NonZeroU64::new(lots)
            .map(Self)
            .ok_or(ValidationError::ZeroQuantity)
    }

    pub const fn lots(self) -> u64 {
        self.0.get()
    }
}

impl fmt::Display for Quantity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.lots().fmt(f)
    }
}

/// Positive limit price measured in instrument-defined ticks.
///
/// Instruments permitting zero or negative prices are outside this
/// initial model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PriceTicks(NonZeroU64);

impl PriceTicks {
    pub fn new(ticks: u64) -> Result<Self, ValidationError> {
        NonZeroU64::new(ticks)
            .map(Self)
            .ok_or(ValidationError::ZeroPrice)
    }

    pub const fn ticks(self) -> u64 {
        self.0.get()
    }
}

impl fmt::Display for PriceTicks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.ticks().fmt(f)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Buy,
    Sell,
}

/// Typed order instruction.
///
/// A limit order always contains a price. A market order cannot
/// accidentally carry one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OrderKind {
    Market,
    Limit { price: PriceTicks },
}

/// Requested order lifetime.
///
/// Adapters must reject unsupported instructions explicitly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeInForce {
    Day,
    GoodTillCancelled,
    ImmediateOrCancel,
    FillOrKill,
}

/// A structurally valid request to create an order.
///
/// Construction does not authorize submission. The execution path
/// must additionally check risk approval, instrument metadata,
/// destination capabilities and operational state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewOrder {
    client_order_id: ClientOrderId,
    instrument_id: InstrumentId,
    side: Side,
    quantity: Quantity,
    kind: OrderKind,
    time_in_force: TimeInForce,
}

impl NewOrder {
    pub fn new(
        client_order_id: ClientOrderId,
        instrument_id: InstrumentId,
        side: Side,
        quantity: Quantity,
        kind: OrderKind,
        time_in_force: TimeInForce,
    ) -> Self {
        Self {
            client_order_id,
            instrument_id,
            side,
            quantity,
            kind,
            time_in_force,
        }
    }

    pub fn client_order_id(&self) -> &ClientOrderId {
        &self.client_order_id
    }

    pub fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    pub fn side(&self) -> Side {
        self.side
    }

    pub fn quantity(&self) -> Quantity {
        self.quantity
    }

    pub fn kind(&self) -> OrderKind {
        self.kind
    }

    pub fn time_in_force(&self) -> TimeInForce {
        self.time_in_force
    }
}
