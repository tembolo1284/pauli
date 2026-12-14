//! Exact instrument units and destination mapping.
//!
//! Decimal scales are limited to 18 places. Formatting uses integer
//! arithmetic and never passes through floating-point values.
//!
//! This metadata does not validate balances, minimum notional,
//! destination order types or risk approval.

use std::error::Error;
use std::fmt;
use std::num::NonZeroU64;

use crate::{InstrumentId, NewOrder, PriceTicks, Quantity};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstrumentError {
    EmptyDestinationSymbol,
    InvalidScale,
    WrongInstrument,
    BelowMinimumQuantity {
        minimum_lots: u64,
        received_lots: u64,
    },
}

impl fmt::Display for InstrumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyDestinationSymbol => {
                write!(f, "destination symbol must not be empty")
            }
            Self::InvalidScale => {
                write!(f, "decimal scale must be between 0 and 18")
            }
            Self::WrongInstrument => {
                write!(f, "order does not match instrument metadata")
            }
            Self::BelowMinimumQuantity {
                minimum_lots,
                received_lots,
            } => {
                write!(
                    f,
                    "quantity {received_lots} is below minimum {minimum_lots} lots"
                )
            }
        }
    }
}

impl Error for InstrumentError {}

/// Defines one integer increment in decimal asset units.
///
/// For example, atoms=100 and scale=8 represents 0.00000100.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecimalIncrement {
    atoms: NonZeroU64,
    scale: u32,
}

impl DecimalIncrement {
    pub fn new(atoms: NonZeroU64, scale: u32) -> Result<Self, InstrumentError> {
        if scale > 18 {
            return Err(InstrumentError::InvalidScale);
        }

        Ok(Self { atoms, scale })
    }

    pub fn atoms(self) -> u64 {
        self.atoms.get()
    }

    pub fn scale(self) -> u32 {
        self.scale
    }

    /// Formats an integer count of increments as an exact decimal.
    ///
    /// Two u64 factors fit within u128, including their maximum values.
    pub fn format_count(self, count: u64) -> String {
        let atoms = u128::from(count) * u128::from(self.atoms.get());

        if self.scale == 0 {
            return atoms.to_string();
        }

        let denominator = 10_u128.pow(self.scale);
        let whole = atoms / denominator;
        let fraction = atoms % denominator;
        let width = self.scale as usize;

        format!("{whole}.{fraction:0width$}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstrumentSpec {
    id: InstrumentId,
    destination_symbol: String,
    quantity_increment: DecimalIncrement,
    price_increment: DecimalIncrement,
    minimum_quantity: Quantity,
}

impl InstrumentSpec {
    pub fn new(
        id: InstrumentId,
        destination_symbol: impl Into<String>,
        quantity_increment: DecimalIncrement,
        price_increment: DecimalIncrement,
        minimum_quantity: Quantity,
    ) -> Result<Self, InstrumentError> {
        let destination_symbol = destination_symbol.into();

        if destination_symbol.trim().is_empty() {
            return Err(InstrumentError::EmptyDestinationSymbol);
        }

        Ok(Self {
            id,
            destination_symbol,
            quantity_increment,
            price_increment,
            minimum_quantity,
        })
    }

    pub fn id(&self) -> &InstrumentId {
        &self.id
    }

    pub fn destination_symbol(&self) -> &str {
        &self.destination_symbol
    }

    pub fn quantity_increment(&self) -> DecimalIncrement {
        self.quantity_increment
    }

    pub fn price_increment(&self) -> DecimalIncrement {
        self.price_increment
    }

    pub fn minimum_quantity(&self) -> Quantity {
        self.minimum_quantity
    }

    pub fn format_quantity(&self, quantity: Quantity) -> String {
        self.quantity_increment.format_count(quantity.lots())
    }

    pub fn format_price(&self, price: PriceTicks) -> String {
        self.price_increment.format_count(price.ticks())
    }

    /// Checks instrument identity and minimum lot quantity only.
    pub fn validate_order(&self, order: &NewOrder) -> Result<(), InstrumentError> {
        if order.instrument_id() != &self.id {
            return Err(InstrumentError::WrongInstrument);
        }

        if order.quantity() < self.minimum_quantity {
            return Err(InstrumentError::BelowMinimumQuantity {
                minimum_lots: self.minimum_quantity.lots(),
                received_lots: order.quantity().lots(),
            });
        }

        Ok(())
    }
}
