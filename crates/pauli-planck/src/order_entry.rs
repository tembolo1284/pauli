//! Pure translation to the Planck version 4 order-entry protocol.
//!
//! The configured instrument mapping is authoritative. The adapter
//! never derives economic units from a numeric symbol ID.

use std::collections::BTreeMap;
use std::num::NonZeroU64;

use pauli_core::instrument::InstrumentSpec;
use pauli_core::venue::ExecutionScope;
use pauli_core::{OrderKind, Side, TimeInForce};

use pauli_submit::venue::{VenueAdapter, VenueClientOrderId, VenueError, VenueOrder, VenueProduct};

use planck_wire::{
    NewOrder as WireOrder, OrderType, Side as WireSide, TimeInForce as WireTimeInForce,
};

use crate::validate_scope;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolBinding {
    symbol_id: u16,
    spec: InstrumentSpec,
    version: NonZeroU64,
}

impl SymbolBinding {
    pub fn new(symbol_id: u16, spec: InstrumentSpec, version: NonZeroU64) -> Self {
        Self {
            symbol_id,
            spec,
            version,
        }
    }

    pub fn symbol_id(&self) -> u16 {
        self.symbol_id
    }

    pub fn spec(&self) -> &InstrumentSpec {
        &self.spec
    }

    pub fn version(&self) -> NonZeroU64 {
        self.version
    }
}

#[derive(Debug)]
pub struct PlanckAdapter {
    scope: ExecutionScope,
    symbols: BTreeMap<u16, SymbolBinding>,
}

impl PlanckAdapter {
    pub fn new(scope: ExecutionScope, bindings: Vec<SymbolBinding>) -> Result<Self, VenueError> {
        validate_scope(&scope).map_err(|_| VenueError::ScopeMismatch)?;

        let mut symbols = BTreeMap::<u16, SymbolBinding>::new();

        for binding in bindings {
            if symbols.contains_key(&binding.symbol_id) {
                return Err(VenueError::MappingMismatch);
            }

            if symbols
                .values()
                .any(|existing| existing.spec.id() == binding.spec.id())
            {
                return Err(VenueError::MappingMismatch);
            }

            symbols.insert(binding.symbol_id, binding);
        }

        if symbols.is_empty() {
            return Err(VenueError::MappingMismatch);
        }

        Ok(Self { scope, symbols })
    }

    pub fn binding(&self, symbol_id: u16) -> Option<&SymbolBinding> {
        self.symbols.get(&symbol_id)
    }
}

impl VenueAdapter for PlanckAdapter {
    type EncodedOrder = WireOrder;

    fn scope(&self) -> &ExecutionScope {
        &self.scope
    }

    fn encode_order(&self, request: &VenueOrder) -> Result<Self::EncodedOrder, VenueError> {
        request.validate_for(&self.scope)?;

        let symbol_id = match &request.product() {
            VenueProduct::PlanckSymbol(value) => *value,
            _ => return Err(VenueError::MappingMismatch),
        };

        let client_order_id = match &request.wire_client_id() {
            VenueClientOrderId::Planck(value) => value.get(),
            _ => return Err(VenueError::MappingMismatch),
        };

        let binding = self
            .symbols
            .get(&symbol_id)
            .ok_or(VenueError::MappingMismatch)?;

        if request.instrument() != binding.spec() || request.spec_version() != binding.version() {
            return Err(VenueError::MappingMismatch);
        }

        let order = request.order();

        binding
            .spec()
            .validate_order(order)
            .map_err(VenueError::Instrument)?;

        // Planck has no post-only instruction in protocol v4.
        // Do not silently substitute an ordinary limit order.
        if request.post_only() {
            return Err(VenueError::UnsupportedInstruction);
        }

        // Start with one explicitly supported instruction.
        if order.time_in_force() != TimeInForce::Day {
            return Err(VenueError::UnsupportedInstruction);
        }

        let price = match order.kind() {
            OrderKind::Limit { price } => {
                i32::try_from(price.ticks()).map_err(|_| VenueError::PriceOutOfRange)?
            }
            OrderKind::Market => {
                return Err(VenueError::UnsupportedInstruction);
            }
        };

        let qty =
            u32::try_from(order.quantity().lots()).map_err(|_| VenueError::QuantityOutOfRange)?;

        let side = match order.side() {
            Side::Buy => WireSide::Buy,
            Side::Sell => WireSide::Sell,
        };

        Ok(WireOrder {
            symbol_id,
            side,
            order_type: OrderType::Limit,
            client_order_id,
            price,
            qty,
            tif: WireTimeInForce::Day,
        })
    }
}
