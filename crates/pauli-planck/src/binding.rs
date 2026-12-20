//! Immutable binding between a Pauli order and its Planck wire order.
//!
//! Historical instrument metadata is retained rather than reconstructed
//! from potentially changed current configuration.
//!
//! A binding is not authorization or a submission claim.

use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::venue::ScopedClientOrderId;
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

use pauli_submit::venue::{VenueAdapter, VenueOrder};

use planck_wire::{
    Message, NewOrder as WireOrder, OrderType, Side as WireSide, TimeInForce as WireTimeInForce,
};

use crate::{ClientIds, PlanckAdapter, PlanckError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderBinding {
    key: ScopedClientOrderId,
    order: NewOrder,
    spec: InstrumentSpec,
    spec_version: NonZeroU64,
    wire: WireOrder,
    first_report: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BindingRecord {
    internal_id: String,
    instrument_id: String,
    destination_symbol: String,
    quantity_atoms: u64,
    quantity_scale: u32,
    price_atoms: u64,
    price_scale: u32,
    minimum_quantity: u64,
    spec_version: u64,
    wire_bytes: Vec<u8>,
    first_report: u64,
}

impl OrderBinding {
    pub(crate) fn prepare(
        ids: &ClientIds,
        adapter: &PlanckAdapter,
        request: &VenueOrder,
        first_report: u64,
    ) -> Result<Self, PlanckError> {
        if request.scope() != ids.scope() || adapter.scope() != ids.scope() {
            return Err(PlanckError::IdentityMismatch);
        }

        if first_report == 0 {
            return Err(PlanckError::InvalidState(
                "invalid registration report boundary",
            ));
        }

        let wire = adapter
            .encode_order(request)
            .map_err(|_| PlanckError::InvalidState("order failed Planck venue validation"))?;

        let key = ScopedClientOrderId::new(
            ids.scope().clone(),
            request.order().client_order_id().clone(),
        );

        let allocated = ids.lookup(&key)?.ok_or(PlanckError::InvalidState(
            "order has no durable numeric identifier",
        ))?;

        if allocated.get() != wire.client_order_id {
            return Err(PlanckError::IdentityMismatch);
        }

        Ok(Self {
            key,
            order: request.order().clone(),
            spec: request.instrument().clone(),
            spec_version: request.spec_version(),
            wire,
            first_report,
        })
    }

    pub fn key(&self) -> &ScopedClientOrderId {
        &self.key
    }

    pub fn order(&self) -> &NewOrder {
        &self.order
    }

    pub fn spec(&self) -> &InstrumentSpec {
        &self.spec
    }

    pub fn spec_version(&self) -> NonZeroU64 {
        self.spec_version
    }

    pub fn wire(&self) -> &WireOrder {
        &self.wire
    }

    pub fn first_report(&self) -> u64 {
        self.first_report
    }

    pub(crate) fn to_record(&self) -> BindingRecord {
        let quantity = self.spec.quantity_increment();
        let price = self.spec.price_increment();

        BindingRecord {
            internal_id: self.order.client_order_id().as_str().to_owned(),

            instrument_id: self.spec.id().as_str().to_owned(),

            destination_symbol: self.spec.destination_symbol().to_owned(),

            quantity_atoms: quantity.atoms(),
            quantity_scale: quantity.scale(),

            price_atoms: price.atoms(),
            price_scale: price.scale(),

            minimum_quantity: self.spec.minimum_quantity().lots(),
            spec_version: self.spec_version.get(),

            wire_bytes: self.wire.to_bytes().to_vec(),

            first_report: self.first_report,
        }
    }

    pub(crate) fn recover(ids: &ClientIds, record: BindingRecord) -> Result<Self, PlanckError> {
        if record.first_report == 0 {
            return Err(PlanckError::CorruptJournal(
                "zero registration report boundary",
            ));
        }

        if record.wire_bytes.len() != WireOrder::SIZE {
            return Err(PlanckError::CorruptJournal("incorrect order wire length"));
        }

        let wire = WireOrder::decode(&record.wire_bytes)?;

        if wire.order_type != OrderType::Limit || wire.tif != WireTimeInForce::Day {
            return Err(PlanckError::CorruptJournal(
                "unsupported stored order instruction",
            ));
        }

        let spec_version = NonZeroU64::new(record.spec_version).ok_or(
            PlanckError::CorruptJournal("zero instrument metadata version"),
        )?;

        let internal_id = ClientOrderId::new(record.internal_id)
            .map_err(|_| PlanckError::CorruptJournal("invalid internal order identifier"))?;

        let instrument_id = InstrumentId::new(record.instrument_id)
            .map_err(|_| PlanckError::CorruptJournal("invalid instrument identifier"))?;

        let quantity_increment = restore_increment(record.quantity_atoms, record.quantity_scale)?;

        let price_increment = restore_increment(record.price_atoms, record.price_scale)?;

        let minimum_quantity = Quantity::new(record.minimum_quantity)
            .map_err(|_| PlanckError::CorruptJournal("invalid minimum quantity"))?;

        let spec = InstrumentSpec::new(
            instrument_id.clone(),
            record.destination_symbol,
            quantity_increment,
            price_increment,
            minimum_quantity,
        )
        .map_err(|_| PlanckError::CorruptJournal("invalid instrument specification"))?;

        let quantity = Quantity::new(u64::from(wire.qty))
            .map_err(|_| PlanckError::CorruptJournal("invalid wire quantity"))?;

        let price_value = u64::try_from(wire.price)
            .map_err(|_| PlanckError::CorruptJournal("negative stored price"))?;

        let price = PriceTicks::new(price_value)
            .map_err(|_| PlanckError::CorruptJournal("invalid stored price"))?;

        let side = match wire.side {
            WireSide::Buy => Side::Buy,
            WireSide::Sell => Side::Sell,
        };

        let order = NewOrder::new(
            internal_id.clone(),
            instrument_id,
            side,
            quantity,
            OrderKind::Limit { price },
            TimeInForce::Day,
        );

        spec.validate_order(&order).map_err(|_| {
            PlanckError::CorruptJournal("stored order conflicts with instrument specification")
        })?;

        let key = ScopedClientOrderId::new(ids.scope().clone(), internal_id);

        let allocated = ids.lookup(&key)?.ok_or(PlanckError::CorruptJournal(
            "missing durable client ID mapping",
        ))?;

        if allocated.get() != wire.client_order_id {
            return Err(PlanckError::IdentityMismatch);
        }

        Ok(Self {
            key,
            order,
            spec,
            spec_version,
            wire,
            first_report: record.first_report,
        })
    }
}

fn restore_increment(atoms: u64, scale: u32) -> Result<DecimalIncrement, PlanckError> {
    let atoms =
        NonZeroU64::new(atoms).ok_or(PlanckError::CorruptJournal("zero instrument increment"))?;

    DecimalIncrement::new(atoms, scale)
        .map_err(|_| PlanckError::CorruptJournal("invalid instrument increment"))
}
