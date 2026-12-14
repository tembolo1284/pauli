//! Normalized execution reports.
//!
//! Adapters must supply execution identifiers that are unique within
//! an order and stable across replay and reconciliation.
//!
//! Trade corrections and execution busts require separate event types
//! and are outside this initial implementation.

use std::fmt;

use crate::{ClientOrderId, PriceTicks, Quantity, ValidationError};

/// Internal normalized execution identifier.
///
/// Uses the same character and length constraints as ClientOrderId.
/// Adapters must map destination identifiers explicitly.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExecutionId(ClientOrderId);

impl ExecutionId {
    pub fn new(value: impl Into<String>) -> Result<Self, ValidationError> {
        ClientOrderId::new(value).map(Self)
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Display for ExecutionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// One execution of an order.
///
/// Quantity is incremental, not cumulative. Adapters receiving
/// cumulative broker reports must normalize them before constructing
/// this type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fill {
    client_order_id: ClientOrderId,
    execution_id: ExecutionId,
    quantity: Quantity,
    price: PriceTicks,
}

impl Fill {
    pub fn new(
        client_order_id: ClientOrderId,
        execution_id: ExecutionId,
        quantity: Quantity,
        price: PriceTicks,
    ) -> Self {
        Self {
            client_order_id,
            execution_id,
            quantity,
            price,
        }
    }

    pub fn client_order_id(&self) -> &ClientOrderId {
        &self.client_order_id
    }

    pub fn execution_id(&self) -> &ExecutionId {
        &self.execution_id
    }

    pub fn quantity(&self) -> Quantity {
        self.quantity
    }

    pub fn price(&self) -> PriceTicks {
        self.price
    }
}
