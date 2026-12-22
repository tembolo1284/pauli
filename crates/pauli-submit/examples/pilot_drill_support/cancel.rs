use super::{Case, Result, order};
use pauli_submit::SubmitError;
use pauli_submit::cancel::{CancelApproval, CancelOutcome, CancelTransport, execute_cancel_once};
use pauli_submit::monitor::{AcceptedClaim, OrderState, assess_order};
use pauli_submit::transport::{HttpReply, TransportFailure, TransportMode};
use serde_json::{Value, json};
use std::{fs::File, path::Path};

struct Venue<'a>(&'a Path, Case, &'a Path);

fn fixture() -> Value {
    serde_json::from_str(include_str!("../../fixtures/monitor-cancel.json")).unwrap()
}

impl CancelTransport for Venue<'_> {
    fn mode(&self) -> TransportMode {
        TransportMode::Simulator
    }

    fn observe(
        &mut self,
        claim: &AcceptedClaim,
    ) -> std::result::Result<(String, Value), SubmitError> {
        let mut lookup = fixture()["lookup"].take();
        lookup["order"]["order_configuration"]["limit_limit_gtc"]["limit_price"] = json!("1237.50");
        let obs = assess_order(claim, claim.portfolio_id(), &lookup)?;
        assert_eq!(obs.state, OrderState::PartiallyFilled);
        Ok((claim.portfolio_id().to_owned(), lookup))
    }

    fn cancel_once(&mut self, id: &str) -> std::result::Result<HttpReply, TransportFailure> {
        assert_eq!(id, "venue-order-1");
        assert!(self.2.with_extension("cancel-intent.json").is_file());
        File::create_new(self.0.join("simulated-cancel"))
            .unwrap()
            .sync_all()
            .unwrap();
        self.1.stop(Case::Cancel);
        Ok(HttpReply {
            status: 200,
            body: serde_json::to_vec(&fixture()["acknowledged"]).unwrap(),
        })
    }
}

pub fn run(root: &Path, claim: &AcceptedClaim, case: Case) -> Result<()> {
    let approval = CancelApproval::approve(
        claim.clone(),
        "offline-drill",
        &claim.confirmation_text(),
        100_000,
    )?;
    let receipt = execute_cancel_once(
        approval,
        root.join("locks"),
        &mut Venue(root, case, claim.path()),
        &mut order::Time(100_000),
    )?;
    receipt.outcome_record?;
    assert_eq!(receipt.outcome, CancelOutcome::Acknowledged);
    Ok(())
}

pub fn reject_repeat(root: &Path, claim: &AcceptedClaim) {
    let error = run(root, claim, Case::Complete).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("cancellation evidence already exists")
    );
}
