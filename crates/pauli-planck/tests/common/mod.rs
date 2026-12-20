//! Shared integration-test fixtures.
//!
//! Individual test binaries intentionally use different
//! subsets of these helpers.

#![allow(dead_code)]

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::num::{NonZeroU16, NonZeroU64};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pauli_core::instrument::{
    DecimalIncrement, InstrumentSpec,
};
use pauli_core::venue::{
    ExecutionEnvironment, ExecutionScope,
    ScopedClientOrderId, VenueId,
};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind,
    PriceTicks, Quantity, Side, TimeInForce,
};

use pauli_planck::{
    ApprovedPaperPlan, ClientIds, OrderRegistry,
    PaperClaims, PaperPlan, PlanckAdapter,
    ReportCheckpoint, ReportJournal, SymbolBinding,
};

use pauli_submit::venue::{
    VenueClientOrderId, VenueOrder, VenueProduct,
};

use planck_wire::{
    LoginAccepted, LoginRequest, Message,
    NewOrder as WireOrder,
    OrderAccepted, VenueMessage,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub const TIMEOUT: Duration = Duration::from_secs(5);
pub const TOKEN: u64 = 12345;

pub struct TestDirectory(PathBuf);

impl TestDirectory {
    pub fn new() -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        let counter =
            COUNTER.fetch_add(1, Ordering::Relaxed);

        let path = std::env::temp_dir().join(format!(
            "pauli-paper-{}-{now}-{counter}",
            std::process::id(),
        ));

        fs::create_dir(&path).unwrap();

        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn scope() -> ExecutionScope {
    ExecutionScope::new(
        VenueId::Planck,
        ExecutionEnvironment::Paper,
        "paper-test",
        "account",
        "portfolio",
    )
    .unwrap()
}

pub fn client_id() -> NonZeroU16 {
    NonZeroU16::new(7).unwrap()
}

pub fn spec() -> InstrumentSpec {
    InstrumentSpec::new(
        InstrumentId::new("PAPER:BTC:USD").unwrap(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::MIN, 8)
            .unwrap(),
        DecimalIncrement::new(NonZeroU64::MIN, 2)
            .unwrap(),
        Quantity::new(1).unwrap(),
    )
    .unwrap()
}

pub struct Fixture {
    pub ids: ClientIds,
    pub reports: ReportJournal,
    pub registry: OrderRegistry,
    pub claims: PaperClaims,
    pub adapter: PlanckAdapter,
    pub spec: InstrumentSpec,
    pub directory: TestDirectory,
}

impl Fixture {
    pub fn new() -> Self {
        let directory = TestDirectory::new();

        let ids = ClientIds::create(
            &directory.join("ids.journal"),
            scope(),
            client_id(),
        )
        .unwrap();

        let checkpoint = ReportCheckpoint::new(
            scope(),
            client_id(),
            NonZeroU64::new(100).unwrap(),
            NonZeroU64::MIN,
        )
        .unwrap();

        let reports = ReportJournal::create(
            &directory.join("reports.journal"),
            &ids,
            &checkpoint,
        )
        .unwrap();

        let registry = OrderRegistry::create(
            &directory.join("orders.journal"),
            &ids,
            &reports,
        )
        .unwrap();

        let claims = PaperClaims::create(
            &directory.join("claims.journal"),
            &registry,
            &reports,
        )
        .unwrap();

        let spec = spec();

        let adapter = PlanckAdapter::new(
            scope(),
            vec![SymbolBinding::new(
                3,
                spec.clone(),
                NonZeroU64::MIN,
            )],
        )
        .unwrap();

        Self {
            ids,
            reports,
            registry,
            claims,
            adapter,
            spec,
            directory,
        }
    }

    pub fn register(
        &mut self,
        internal_id: &str,
    ) -> u64 {
        let internal_id =
            ClientOrderId::new(internal_id).unwrap();

        let key = ScopedClientOrderId::new(
            scope(),
            internal_id.clone(),
        );

        let wire_id = self.ids.allocate(&key).unwrap();

        let order = NewOrder::new(
            internal_id,
            self.spec.id().clone(),
            Side::Buy,
            Quantity::new(10).unwrap(),
            OrderKind::Limit {
                price: PriceTicks::new(10_004).unwrap(),
            },
            TimeInForce::Day,
        );

        let request = VenueOrder::new(
            scope(),
            order,
            self.spec.clone(),
            NonZeroU64::MIN,
            VenueProduct::PlanckSymbol(3),
            VenueClientOrderId::Planck(wire_id),
            false,
        )
        .unwrap();

        self.registry.register(
            &self.ids,
            &self.reports,
            &self.adapter,
            &request,
        )
        .unwrap()
    }

    pub fn plan(&self, wire_id: u64) -> PaperPlan {
        PaperPlan::prepare(
            &self.registry,
            &self.reports,
            wire_id,
            30_000,
        )
        .unwrap()
    }

    /// Synthetic approval for tests only.
    pub fn approve(&self, wire_id: u64) -> ApprovedPaperPlan {
        let plan = self.plan(wire_id);

        let confirmation = plan.confirmation();

        plan.approve(&confirmation).unwrap()
    }

    pub fn record(&mut self, message: VenueMessage) {
        let current =
            self.reports.checkpoint().clone();

        let next = ReportCheckpoint::new(
            current.scope().clone(),
            current.client_id(),
            current.epoch(),
            NonZeroU64::new(
                current.next_report().get() + 1,
            )
            .unwrap(),
        )
        .unwrap();

        self.reports.append(
            &current,
            &message,
            &next,
        )
        .unwrap();
    }
}

pub fn spawn_venue<F>(
    action: F,
) -> (SocketAddr, JoinHandle<()>)
where
    F: FnOnce(TcpStream) + Send + 'static,
{
    let listener =
        TcpListener::bind("127.0.0.1:0").unwrap();

    let address = listener.local_addr().unwrap();

    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();

        stream.set_read_timeout(Some(TIMEOUT)).unwrap();
        stream.set_write_timeout(Some(TIMEOUT)).unwrap();

        action(stream);
    });

    (address, handle)
}

pub fn read_login(
    stream: &mut TcpStream,
) -> LoginRequest {
    let mut bytes = [0_u8; LoginRequest::SIZE];

    stream.read_exact(&mut bytes).unwrap();

    LoginRequest::decode(&bytes).unwrap()
}

pub fn read_order(
    stream: &mut TcpStream,
) -> WireOrder {
    let mut bytes = [0_u8; WireOrder::SIZE];

    stream.read_exact(&mut bytes).unwrap();

    WireOrder::decode(&bytes).unwrap()
}

pub fn send_login(
    stream: &mut TcpStream,
    next: u64,
    live_from: u64,
    high_water: u64,
) {
    let login = LoginAccepted {
        session_id: 7,
        idle_timeout_ms: 3000,
        epoch: 100,
        next_report: next,
        live_from,
        last_client_order_id: high_water,
    };

    stream.write_all(&login.to_bytes()).unwrap();
}

pub fn accepted(
    client_order_id: u64,
    order_id: u64,
) -> OrderAccepted {
    OrderAccepted {
        client_order_id,
        order_id,
        timestamp: 1000,
    }
}

pub fn expect_no_more_bytes(stream: &mut TcpStream) {
    let mut byte = [0_u8; 1];

    assert_eq!(
        stream.read(&mut byte).unwrap(),
        0,
        "unexpected extra transmission"
    );
}
