use std::error::Error;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::num::{NonZeroU16, NonZeroU64};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, ScopedClientOrderId, VenueId};

use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

use pauli_planck::{
    CancelClaims, CancelPlan, ClientIds, OrderRegistry, PaperClaims, PaperPlan, PaperWriteOutcome,
    PlanckAdapter, ReportJournal, SymbolBinding, TcpSession,
};

use pauli_submit::venue::{VenueClientOrderId, VenueOrder, VenueProduct};

use planck_wire::{
    Executed, Liquidity, LoginAccepted, LoginRequest, Message, NewOrder as WireOrder, OrderAccepted,
};

fn main() -> Result<(), Box<dyn Error>> {
    let directory = artifact_directory()?;

    let scope = ExecutionScope::new(
        VenueId::Planck,
        ExecutionEnvironment::Paper,
        "cancel-approval-demo",
        "fictional-account",
        "fictional-portfolio",
    )?;

    let client_id = NonZeroU16::new(7).unwrap();

    let mut ids = ClientIds::create(&directory.join("ids.journal"), scope.clone(), client_id)?;

    let checkpoint = pauli_planck::ReportCursor::from_login(
        &ids,
        None,
        LoginAccepted {
            session_id: client_id.get(),
            idle_timeout_ms: 3000,
            epoch: 100,
            next_report: 1,
            live_from: 1,
            last_client_order_id: 0,
            venue: planck_wire::VenueId {
                history_high: 1,
                history_low: 2,
                generation: 1,
            },
        },
    )?
    .checkpoint()
    .clone();

    let mut reports = ReportJournal::create(&directory.join("reports.journal"), &ids, &checkpoint)?;

    let mut registry = OrderRegistry::create(&directory.join("orders.journal"), &ids, &reports)?;

    let mut submissions =
        PaperClaims::create(&directory.join("claims.journal"), &registry, &reports)?;

    let cancels = CancelClaims::create(
        &directory.join("cancels.journal"),
        &submissions,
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
        vec![SymbolBinding::new(3, spec.clone(), NonZeroU64::MIN)],
    )?;

    let internal_id = ClientOrderId::new("cancel-demo-001")?;

    let key = ScopedClientOrderId::new(scope.clone(), internal_id.clone());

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

    registry.register(&ids, &reports, &adapter, &request)?;

    let listener = TcpListener::bind("127.0.0.1:0")?;

    let address = listener.local_addr()?;

    let timeout = Duration::from_secs(5);

    let venue = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();

        stream.set_read_timeout(Some(timeout)).unwrap();
        stream.set_write_timeout(Some(timeout)).unwrap();

        let mut login = [0_u8; LoginRequest::SIZE];

        stream.read_exact(&mut login).unwrap();

        let login = LoginRequest::decode(&login).unwrap();

        assert_eq!(login.client_id, 7);

        let response = LoginAccepted {
            session_id: 7,
            idle_timeout_ms: 3000,
            epoch: 100,
            next_report: 1,
            live_from: 1,
            last_client_order_id: 0,
            venue: planck_wire::VenueId {
                history_high: 1,
                history_low: 2,
                generation: 1,
            },
        };

        stream.write_all(&response.to_bytes()).unwrap();

        let mut order = [0_u8; WireOrder::SIZE];

        stream.read_exact(&mut order).unwrap();

        let order = WireOrder::decode(&order).unwrap();

        assert_eq!(order.client_order_id, 1);
        assert_eq!(order.qty, 10);

        let accepted = OrderAccepted {
            client_order_id: order.client_order_id,
            order_id: 55,
            timestamp: 1000,
        };

        stream.write_all(&accepted.to_bytes()).unwrap();

        let execution = Executed {
            order_id: 55,
            match_id: 99,
            price: 10_004,
            qty: 4,
            leaves: 6,
            timestamp: 2000,
            liquidity: Liquidity::Maker,
        };

        stream.write_all(&execution.to_bytes()).unwrap();

        // No cancellation is expected in this demonstration.
        let mut extra = [0_u8; 1];

        assert_eq!(stream.read(&mut extra).unwrap(), 0);
    });

    let mut session =
        TcpSession::connect(address, &ids, Some(reports.checkpoint()), 12345, timeout)?;

    let submission = PaperPlan::prepare(&registry, &reports, wire_id.get(), 30_000)?;

    // Synthetic authorization exclusively for the
    // fictional order on this private mock venue.
    let confirmation = submission.confirmation();

    let approved = submission.approve(&confirmation)?;

    let result = session.submit_paper(&registry, &reports, &mut submissions, approved)?;

    assert_eq!(result.outcome, PaperWriteOutcome::WriteCompleted);

    result.persistence?;

    session.receive(&mut reports)?.persistence?;
    session.receive(&mut reports)?.persistence?;

    let plan = CancelPlan::prepare(&submissions, &registry, &reports, wire_id.get(), 30_000)?;

    println!("Pauli paper cancellation approval");
    println!("Mode: fictional local mock venue");
    println!("Artifacts: {}", directory.display());

    println!("Wire client ID: {}", plan.wire_client_id());
    println!("Accepted venue ID: {}", plan.venue_order_id());

    println!("Observed remaining lots: {}", plan.observed_open_lots());

    println!("Report boundary: {}", plan.report_boundary());
    println!("Cancellation digest: {}", plan.digest());
    println!("Expiry in Unix milliseconds: {}", plan.expires_ms());

    println!("Required confirmation:");
    println!("{}", plan.confirmation());

    assert!(cancels.is_empty());

    println!("Cancellation claims: {}", cancels.len());
    println!("Cancellation preparation: PASSED");

    session.close();

    venue.join().expect("mock venue thread failed");

    println!("No cancellation was transmitted.");
    println!("No Coinbase connection was established.");
    println!("No real-money order was submitted.");

    Ok(())
}

fn artifact_directory() -> Result<PathBuf, Box<dyn Error>> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();

    let root = PathBuf::from("artifacts/planck-cancel-approval");

    fs::create_dir_all(&root)?;

    let directory = root.join(format!("{}-{now}", std::process::id(),));

    fs::create_dir(&directory)?;

    Ok(directory)
}
