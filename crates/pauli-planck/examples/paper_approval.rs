use std::error::Error;
use std::fs;
use std::num::{NonZeroU16, NonZeroU64};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use pauli_core::instrument::{
    DecimalIncrement, InstrumentSpec,
};

use pauli_core::venue::{
    ExecutionEnvironment, ExecutionScope,
    ScopedClientOrderId, VenueId,
};

use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder,
    OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

use pauli_planck::{
    ClientIds, OrderRegistry, PaperClaims, PaperPlan,
    PlanckAdapter, ReportCheckpoint, ReportJournal,
    SymbolBinding,
};

use pauli_submit::venue::{
    VenueClientOrderId, VenueOrder, VenueProduct,
};

fn main() -> Result<(), Box<dyn Error>> {
    let directory = artifact_directory()?;

    // Fictional paper fixture. No actual venue connection.
    let scope = ExecutionScope::new(
        VenueId::Planck,
        ExecutionEnvironment::Paper,
        "paper-approval-demo",
        "demo-account",
        "demo-portfolio",
    )?;

    let client_id = NonZeroU16::new(7).unwrap();

    let mut ids = ClientIds::create(
        &directory.join("ids.journal"),
        scope.clone(),
        client_id,
    )?;

    let checkpoint = ReportCheckpoint::new(
        scope.clone(),
        client_id,
        NonZeroU64::new(100).unwrap(),
        NonZeroU64::MIN,
    )?;

    let reports = ReportJournal::create(
        &directory.join("reports.journal"),
        &ids,
        &checkpoint,
    )?;

    let mut registry = OrderRegistry::create(
        &directory.join("orders.journal"),
        &ids,
        &reports,
    )?;

    let claims = PaperClaims::create(
        &directory.join("claims.journal"),
        &registry,
        &reports,
    )?;

    let spec = InstrumentSpec::new(
        InstrumentId::new("PAPER:BTC:USD")?,
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::MIN, 8)?,
        DecimalIncrement::new(NonZeroU64::MIN, 2)?,
        Quantity::new(1)?,
    )?;

    let adapter = PlanckAdapter::new(
        scope.clone(),
        vec![SymbolBinding::new(
            3,
            spec.clone(),
            NonZeroU64::MIN,
        )],
    )?;

    let internal_id =
        ClientOrderId::new("paper-approval-001")?;

    let key = ScopedClientOrderId::new(
        scope.clone(),
        internal_id.clone(),
    );

    let wire_id = ids.allocate(&key)?;

    let order = NewOrder::new(
        internal_id,
        spec.id().clone(),
        Side::Buy,
        Quantity::new(10)?,
        OrderKind::Limit {
            price: PriceTicks::new(10_004)?,
        },
        TimeInForce::Day,
    );

    let request = VenueOrder::new(
        scope,
        order,
        spec,
        NonZeroU64::MIN,
        VenueProduct::PlanckSymbol(3),
        VenueClientOrderId::Planck(wire_id),
        false,
    )?;

    registry.register(
        &ids,
        &reports,
        &adapter,
        &request,
    )?;

    let binding =
        registry.get(wire_id.get()).unwrap();

    let wire = binding.wire();

    let raw = wire.to_bytes();

    let wire_hex = raw
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join("");

    let plan = PaperPlan::prepare(
        &registry,
        &reports,
        wire_id.get(),
        30_000,
    )?;

    println!("Pauli supervised paper approval demonstration");
    println!("Mode: offline paper preparation");
    println!("Artifacts: {}", directory.display());

    println!(
        "Internal order ID: {}",
        binding.order().client_order_id()
    );

    println!(
        "Instrument: {}",
        binding.spec().id()
    );

    println!("Planck symbol ID: {}", wire.symbol_id);
    println!("Wire client ID: {}", wire.client_order_id);
    println!("Side: {:?}", wire.side);
    println!("Time in force: {:?}", wire.tif);
    println!("Quantity in lots: {}", wire.qty);
    println!("Limit price in ticks: {}", wire.price);

    println!(
        "Quantity in economic units: {}",
        binding.spec().format_quantity(
            binding.order().quantity(),
        )
    );

    println!(
        "Limit price in economic units: {}",
        binding.spec().price_increment().format_count(
            u64::try_from(wire.price)?,
        )
    );

    println!("Exact wire bytes: {wire_hex}");
    println!("Plan digest: {}", plan.digest());

    println!(
        "Report boundary: {}",
        plan.report_boundary()
    );

    println!(
        "Expires at Unix milliseconds: {}",
        plan.expires_ms()
    );

    println!("Required confirmation:");
    println!("{}", plan.confirmation());

    assert!(claims.is_empty());
    assert!(!claims.is_claimed(wire_id.get()));

    assert!(reports.reports().is_empty());

    println!("Prepared paper plan: PASSED");
    println!("Durable send claims: {}", claims.len());
    println!("No operator approval was created.");
    println!("No network connection was established.");
    println!("No order was submitted.");

    Ok(())
}

fn artifact_directory() -> Result<PathBuf, Box<dyn Error>> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_nanos();

    let root = PathBuf::from(
        "artifacts/planck-paper-approval",
    );

    fs::create_dir_all(&root)?;

    let directory = root.join(format!(
        "{}-{now}",
        std::process::id(),
    ));

    fs::create_dir(&directory)?;

    Ok(directory)
}
