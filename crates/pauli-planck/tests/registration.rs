use std::fs;
use std::num::{NonZeroU16, NonZeroU64};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, ScopedClientOrderId, VenueId};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

use pauli_planck::{
    ClientIds, OrderRegistry, PlanckAdapter, PlanckError, ReportCheckpoint, ReportJournal,
    SymbolBinding,
};

use pauli_submit::venue::{VenueClientOrderId, VenueOrder, VenueProduct};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    directory: PathBuf,
    ids: ClientIds,
    reports: ReportJournal,
    adapter: PlanckAdapter,
    spec: InstrumentSpec,
}

impl Fixture {
    fn new() -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);

        let directory = std::env::temp_dir().join(format!(
            "pauli-registration-{}-{now}-{counter}",
            std::process::id(),
        ));

        fs::create_dir(&directory).unwrap();

        let scope = ExecutionScope::new(
            VenueId::Planck,
            ExecutionEnvironment::OfflineSimulation,
            "registration-test",
            "account",
            "portfolio",
        )
        .unwrap();

        let client_id = NonZeroU16::new(7).unwrap();

        let ids =
            ClientIds::create(&directory.join("ids.journal"), scope.clone(), client_id).unwrap();

        let checkpoint = ReportCheckpoint::new(
            scope.clone(),
            client_id,
            NonZeroU64::new(100).unwrap(),
            NonZeroU64::MIN,
        )
        .unwrap();

        let reports =
            ReportJournal::create(&directory.join("reports.journal"), &ids, &checkpoint).unwrap();

        let spec = InstrumentSpec::new(
            InstrumentId::new("PAPER:BTC:USD").unwrap(),
            "BTC-USD",
            DecimalIncrement::new(NonZeroU64::MIN, 8).unwrap(),
            DecimalIncrement::new(NonZeroU64::MIN, 2).unwrap(),
            Quantity::new(1).unwrap(),
        )
        .unwrap();

        let adapter = PlanckAdapter::new(
            scope,
            vec![SymbolBinding::new(3, spec.clone(), NonZeroU64::MIN)],
        )
        .unwrap();

        Self {
            directory,
            ids,
            reports,
            adapter,
            spec,
        }
    }

    fn registry_path(&self) -> PathBuf {
        self.directory.join("orders.journal")
    }

    fn registry(&self) -> OrderRegistry {
        OrderRegistry::create(&self.registry_path(), &self.ids, &self.reports).unwrap()
    }

    fn request(&self, internal_id: &str, wire_id: u64) -> VenueOrder {
        let order = NewOrder::new(
            ClientOrderId::new(internal_id).unwrap(),
            self.spec.id().clone(),
            Side::Buy,
            Quantity::new(10).unwrap(),
            OrderKind::Limit {
                price: PriceTicks::new(10_004).unwrap(),
            },
            TimeInForce::Day,
        );

        VenueOrder::new(
            self.ids.scope().clone(),
            order,
            self.spec.clone(),
            NonZeroU64::MIN,
            VenueProduct::PlanckSymbol(3),
            VenueClientOrderId::Planck(NonZeroU64::new(wire_id).unwrap()),
            false,
        )
        .unwrap()
    }

    fn allocate(&mut self, internal_id: &str) -> u64 {
        let key = ScopedClientOrderId::new(
            self.ids.scope().clone(),
            ClientOrderId::new(internal_id).unwrap(),
        );

        self.ids.allocate(&key).unwrap().get()
    }

    fn register(
        &self,
        registry: &mut OrderRegistry,
        request: &VenueOrder,
    ) -> Result<u64, PlanckError> {
        registry.register(&self.ids, &self.reports, &self.adapter, request)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

#[test]
fn valid_registration_survives_recovery() {
    let mut fixture = Fixture::new();
    let mut registry = fixture.registry();

    let wire_id = fixture.allocate("order-001");

    let request = fixture.request("order-001", wire_id);

    fixture.register(&mut registry, &request).unwrap();

    let original = registry.get(wire_id).unwrap().clone();

    assert_eq!(original.wire().qty, 10);
    assert_eq!(original.wire().price, 10_004);
    assert_eq!(original.first_report(), 1);

    drop(registry);

    let recovered =
        OrderRegistry::recover(&fixture.registry_path(), &fixture.ids, &fixture.reports).unwrap();

    assert_eq!(recovered.get(wire_id).unwrap(), &original);
}

#[test]
fn numeric_mapping_must_exist_before_registration() {
    let fixture = Fixture::new();
    let mut registry = fixture.registry();

    let request = fixture.request("missing", 1);

    assert!(fixture.register(&mut registry, &request).is_err());

    assert!(registry.is_empty());
}

#[test]
fn wrong_numeric_mapping_is_rejected() {
    let mut fixture = Fixture::new();
    let mut registry = fixture.registry();

    fixture.allocate("order-001");

    let request = fixture.request("order-001", 2);

    assert!(matches!(
        fixture.register(&mut registry, &request),
        Err(PlanckError::IdentityMismatch)
    ));

    assert!(registry.is_empty());
}

#[test]
fn duplicate_registration_is_rejected() {
    let mut fixture = Fixture::new();
    let mut registry = fixture.registry();

    let wire_id = fixture.allocate("order-001");

    let request = fixture.request("order-001", wire_id);

    fixture.register(&mut registry, &request).unwrap();

    assert!(fixture.register(&mut registry, &request).is_err());

    assert_eq!(registry.len(), 1);
}

#[test]
fn existing_registry_is_not_overwritten() {
    let fixture = Fixture::new();

    let registry = fixture.registry();

    drop(registry);

    assert!(
        OrderRegistry::create(&fixture.registry_path(), &fixture.ids, &fixture.reports,).is_err()
    );
}

#[test]
fn registry_requires_exclusive_writer_ownership() {
    let fixture = Fixture::new();

    let registry = fixture.registry();

    assert!(
        OrderRegistry::recover(&fixture.registry_path(), &fixture.ids, &fixture.reports,).is_err()
    );

    drop(registry);

    assert!(
        OrderRegistry::recover(&fixture.registry_path(), &fixture.ids, &fixture.reports,).is_ok()
    );
}

#[test]
fn changed_registration_bytes_are_rejected() {
    let mut fixture = Fixture::new();
    let mut registry = fixture.registry();

    let wire_id = fixture.allocate("order-001");

    fixture
        .register(&mut registry, &fixture.request("order-001", wire_id))
        .unwrap();

    drop(registry);

    let path = fixture.registry_path();

    let mut bytes = fs::read(&path).unwrap();

    let index = bytes.len() - 2;

    bytes[index] = if bytes[index] == b'1' { b'2' } else { b'1' };

    fs::write(&path, &bytes).unwrap();

    assert!(matches!(
        OrderRegistry::recover(&path, &fixture.ids, &fixture.reports,),
        Err(PlanckError::CorruptJournal(_))
    ));

    assert_eq!(fs::read(&path).unwrap(), bytes);
}
