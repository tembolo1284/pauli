//! Fixed fictional instruments, client identities and orders
//! for the isolated two-party experiment.

use std::num::{NonZeroU16, NonZeroU64};
use std::path::Path;

use pauli_core::instrument::{
    DecimalIncrement, InstrumentSpec,
};

use pauli_core::venue::{
    ExecutionEnvironment, ExecutionScope, ScopedClientOrderId,
    VenueId,
};

use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind,
    PriceTicks, Quantity, Side, TimeInForce,
};

use pauli_planck::{PlanckAdapter, SymbolBinding};

use pauli_submit::venue::{
    VenueClientOrderId, VenueOrder, VenueProduct,
};

use super::contract::{
    MAKER_LOTS, PRICE_TICKS, TAKER_LOTS,
};

use super::store::{ClientStore, LabResult, invalid};

pub const WIRE_ID: u64 = 1;
const SYMBOL_ID: u16 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Maker,
    Taker,
}

impl Role {
    pub fn directory(self) -> &'static str {
        match self {
            Self::Maker => "maker",
            Self::Taker => "taker",
        }
    }

    pub fn client_id(self) -> NonZeroU16 {
        match self {
            Self::Maker => NonZeroU16::new(7).unwrap(),
            Self::Taker => NonZeroU16::new(8).unwrap(),
        }
    }

    fn client_order_name(self) -> &'static str {
        match self {
            Self::Maker => "paper-maker-001",
            Self::Taker => "paper-taker-001",
        }
    }

    fn side(self) -> Side {
        match self {
            Self::Maker => Side::Buy,
            Self::Taker => Side::Sell,
        }
    }

    fn lots(self) -> u64 {
        match self {
            Self::Maker => u64::from(MAKER_LOTS),
            Self::Taker => u64::from(TAKER_LOTS),
        }
    }

    pub fn scope(
        self,
        root: &Path,
    ) -> LabResult<ExecutionScope> {
        let run_name = root
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .ok_or_else(|| {
                invalid("missing paper laboratory run identity")
            })?;

        let instance = format!("planck-lab-{run_name}");

        let (account, portfolio) = match self {
            Self::Maker => (
                "fictional-maker-account",
                "fictional-maker-portfolio",
            ),

            Self::Taker => (
                "fictional-taker-account",
                "fictional-taker-portfolio",
            ),
        };

        Ok(ExecutionScope::new(
            VenueId::Planck,
            ExecutionEnvironment::Paper,
            instance,
            account,
            portfolio,
        )?)
    }
}

fn instrument() -> LabResult<InstrumentSpec> {
    Ok(InstrumentSpec::new(
        InstrumentId::new("PAPER-ASSET-USD")?,
        "PAPER-ASSET-USD",
        DecimalIncrement::new(NonZeroU64::MIN, 0)?,
        DecimalIncrement::new(NonZeroU64::MIN, 2)?,
        Quantity::new(1)?,
    )?)
}

/// Allocate and register the exact order before submission.
///
/// Neither this function nor VenueOrder construction sends
/// anything to Planck.
pub fn register_order(
    store: &mut ClientStore,
    role: Role,
) -> LabResult<()> {
    let scope = store.ids.scope().clone();
    let spec = instrument()?;

    let adapter = PlanckAdapter::new(
        scope.clone(),
        vec![SymbolBinding::new(
            SYMBOL_ID,
            spec.clone(),
            NonZeroU64::MIN,
        )],
    )?;

    let client_order_id =
        ClientOrderId::new(role.client_order_name())?;

    let key = ScopedClientOrderId::new(
        scope.clone(),
        client_order_id.clone(),
    );

    let wire_id = store.ids.allocate(&key)?;

    if wire_id.get() != WIRE_ID {
        return Err(invalid(
            "fresh paper client did not allocate its first wire ID",
        )
        .into());
    }

    let order = NewOrder::new(
        client_order_id,
        spec.id().clone(),
        role.side(),
        Quantity::new(role.lots())?,
        OrderKind::Limit {
            price: PriceTicks::new(
                u64::try_from(PRICE_TICKS)?,
            )?,
        },
        TimeInForce::Day,
    );

    let request = VenueOrder::new(
        scope,
        order,
        spec,
        NonZeroU64::MIN,
        VenueProduct::PlanckSymbol(SYMBOL_ID),
        VenueClientOrderId::Planck(wire_id),
        false,
    )?;

    store.registry.register(
        &store.ids,
        &store.reports,
        &adapter,
        &request,
    )?;

    Ok(())
}
