//! Append-only registration of exact paper order instructions.
//!
//! Registration is not a send claim.
//! Recovery never transmits an order.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use pauli_core::venue::ExecutionEnvironment;
use pauli_submit::venue::VenueOrder;

use crate::binding::BindingRecord;
use crate::storage::JournalStorage;
use crate::{ClientIds, OrderBinding, PlanckAdapter, PlanckError, ReportCheckpoint, ReportJournal};

const FORMAT_VERSION: u32 = 1;
const JOURNAL_KIND: &str = "planck-order-registration";

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    kind: String,
    version: u32,
    environment: String,
    instance_id: String,
    account_id: String,
    portfolio_id: String,
    client_id: u16,
    epoch: u64,
}

impl Header {
    fn new(checkpoint: &ReportCheckpoint) -> Result<Self, PlanckError> {
        let scope = checkpoint.scope();

        crate::validate_scope(scope)?;

        let environment = match scope.environment() {
            ExecutionEnvironment::Paper => "paper",
            ExecutionEnvironment::OfflineSimulation => "simulation",
            _ => return Err(PlanckError::InvalidScope),
        };

        Ok(Self {
            kind: JOURNAL_KIND.to_owned(),
            version: FORMAT_VERSION,
            environment: environment.to_owned(),
            instance_id: scope.instance_id().to_string(),
            account_id: scope.account_id().to_string(),
            portfolio_id: scope.portfolio_id().to_string(),
            client_id: checkpoint.client_id().get(),
            epoch: checkpoint.epoch().get(),
        })
    }
}

pub struct OrderRegistry {
    storage: JournalStorage,
    header: Header,
    bindings: BTreeMap<u64, OrderBinding>,
    last_boundary: u64,
}

impl OrderRegistry {
    /// Create the registry only at the start of a report stream.
    pub fn create(
        path: &Path,
        ids: &ClientIds,
        reports: &ReportJournal,
    ) -> Result<Self, PlanckError> {
        validate_context(ids, reports)?;

        if reports.checkpoint().next_report().get() != 1 {
            return Err(PlanckError::InvalidState(
                "cannot create registry after report history exists",
            ));
        }

        let header = Header::new(reports.checkpoint())?;

        let bytes = serde_json::to_vec(&header)?;

        let storage = JournalStorage::create(path, &bytes)?;

        Ok(Self {
            storage,
            header,
            bindings: BTreeMap::new(),
            last_boundary: 1,
        })
    }

    /// Recover previously registered instructions.
    ///
    /// Historical metadata is recovered from durable records.
    /// Current venue configuration is not substituted for it.
    pub fn recover(
        path: &Path,
        ids: &ClientIds,
        reports: &ReportJournal,
    ) -> Result<Self, PlanckError> {
        validate_context(ids, reports)?;

        let expected = Header::new(reports.checkpoint())?;

        let (storage, records) = JournalStorage::recover(path)?;

        let mut records = records.into_iter();

        let header_bytes = records
            .next()
            .ok_or(PlanckError::CorruptJournal("missing registration header"))?;

        let header: Header = serde_json::from_slice(&header_bytes)?;

        if header != expected {
            return Err(PlanckError::IdentityMismatch);
        }

        let mut bindings = BTreeMap::new();
        let mut last_boundary = 1;

        let report_boundary = reports.checkpoint().next_report().get();

        for bytes in records {
            let record: BindingRecord = serde_json::from_slice(&bytes)?;

            let binding = OrderBinding::recover(ids, record)?;

            if binding.first_report() < last_boundary || binding.first_report() > report_boundary {
                return Err(PlanckError::CorruptJournal(
                    "inconsistent registration report boundary",
                ));
            }

            last_boundary = binding.first_report();

            let wire_id = binding.wire().client_order_id;

            if bindings.insert(wire_id, binding).is_some() {
                return Err(PlanckError::CorruptJournal("duplicate order registration"));
            }
        }

        Ok(Self {
            storage,
            header,
            bindings,
            last_boundary,
        })
    }

    pub fn len(&self) -> usize {
        self.bindings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }

    pub fn get(&self, wire_client_id: u64) -> Option<&OrderBinding> {
        self.bindings.get(&wire_client_id)
    }

    pub fn bindings(&self) -> &BTreeMap<u64, OrderBinding> {
        &self.bindings
    }

    pub fn ensure_healthy(&self) -> Result<(), PlanckError> {
        self.storage.ensure_healthy()
    }

    pub(crate) fn validate_reports(&self, reports: &ReportJournal) -> Result<(), PlanckError> {
        self.ensure_healthy()?;
        reports.ensure_healthy()?;

        if self.header != Header::new(reports.checkpoint())? {
            return Err(PlanckError::IdentityMismatch);
        }

        if self.last_boundary > reports.checkpoint().next_report().get() {
            return Err(PlanckError::InvalidState(
                "report journal is behind registration history",
            ));
        }

        Ok(())
    }

    /// Register one exact order instruction.
    ///
    /// The numeric client ID must already exist in ClientIds.
    /// A second registration for the same numeric ID is refused.
    pub fn register(
        &mut self,
        ids: &ClientIds,
        reports: &ReportJournal,
        adapter: &PlanckAdapter,
        request: &VenueOrder,
    ) -> Result<u64, PlanckError> {
        validate_context(ids, reports)?;

        self.validate_reports(reports)?;

        let boundary = reports.checkpoint().next_report().get();

        let binding = OrderBinding::prepare(ids, adapter, request, boundary)?;

        let wire_id = binding.wire().client_order_id;

        if self.bindings.contains_key(&wire_id) {
            return Err(PlanckError::InvalidState(
                "order identifier is already registered",
            ));
        }

        let payload = serde_json::to_vec(&binding.to_record())?;

        self.storage.append(&payload)?;

        self.bindings.insert(wire_id, binding);

        self.last_boundary = boundary;

        Ok(wire_id)
    }
}

fn validate_context(ids: &ClientIds, reports: &ReportJournal) -> Result<(), PlanckError> {
    reports.ensure_healthy()?;
    ids.check_venue_high_water(0)?;

    let checkpoint = reports.checkpoint();

    if checkpoint.scope() != ids.scope() || checkpoint.client_id() != ids.client_id() {
        return Err(PlanckError::IdentityMismatch);
    }

    Ok(())
}
