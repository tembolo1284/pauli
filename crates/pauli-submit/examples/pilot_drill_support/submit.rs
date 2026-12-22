use super::{Case, Result, cancel, order, settle};
use pauli_submit::SubmitError;
use pauli_submit::account_lock::PortfolioLease;
use pauli_submit::admission::check_new_attempt;
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::execution::execute_once;
use pauli_submit::final_checks::FinalValidator;
use pauli_submit::guard::claim_once;
use pauli_submit::monitor::AcceptedClaim;
use pauli_submit::plan::PlanMode;
use pauli_submit::transport::{HttpReply, SubmissionTransport, TransportFailure, TransportMode};
use serde_json::{Value, json};
use std::{fs::File, path::Path};

struct Gate(Case, usize);

impl FinalValidator for Gate {
    fn check(
        &mut self,
        a: &ApprovedPlan,
        mode: TransportMode,
        now: u64,
    ) -> std::result::Result<(), SubmitError> {
        assert_eq!(mode, TransportMode::Simulator);
        assert_eq!(a.plan().mode(), PlanMode::OfflineOnly);
        a.validate(now)?;
        self.1 += 1;
        if self.1 == 2 {
            self.0.stop(Case::Marker);
        }
        Ok(())
    }
}

struct Venue<'a>(&'a Path, Case, &'a Path);

impl SubmissionTransport for Venue<'_> {
    fn mode(&self) -> TransportMode {
        TransportMode::Simulator
    }

    fn submit_once(&mut self, payload: &Value) -> std::result::Result<HttpReply, TransportFailure> {
        assert!(self.2.with_extension("started.json").is_file());
        let mut file = File::create_new(self.0.join("simulated-request.json")).unwrap();
        serde_json::to_writer(&mut file, payload).unwrap();
        file.sync_all().unwrap();
        self.1.stop(Case::LostReply);
        let reply = match self.1 {
            Case::Timeout => return Err(TransportFailure::Timeout),
            Case::Decline => {
                json!({"success":false,"error_response":{"error":"INSUFFICIENT_FUND"}})
            }
            _ => json!({"success":true,"success_response":{
                "order_id":"venue-order-1","client_order_id":payload["client_order_id"],
                "product_id":payload["product_id"],"side":payload["side"]
            }}),
        };
        Ok(HttpReply {
            status: 200,
            body: serde_json::to_vec(&reply).unwrap(),
        })
    }
}

pub fn run(root: &Path, case: Case) -> Result<()> {
    let a = order::prepare(root)?;
    let claims = root.join("claims");
    let lease = PortfolioLease::acquire(root.join("locks"), a.plan().portfolio_id())?;
    check_new_attempt(&claims, &lease, &a)?;
    let permit = claim_once(&claims, a, 2200)?;
    let path = permit.attempt_path().to_owned();
    case.stop(Case::Claim);
    let receipt = execute_once(
        permit,
        &mut Venue(root, case, &path),
        &mut Gate(case, 0),
        &mut order::Time(2200),
    );
    receipt.outcome_record?;
    case.stop(Case::Accepted);
    drop(lease);
    if case.cancelled() {
        let claim = AcceptedClaim::load(path)?;
        cancel::run(root, &claim, case)?;
        settle::publish(&claim)?;
        case.stop(Case::Checkpoint);
        settle::record(root, &claim)?;
    }
    Ok(())
}
