use super::{Result, order};
use pauli_submit::completion::{record_completion, recover_completion, terminal_directory};
use pauli_submit::evidence::VenueEvidence;
use pauli_submit::monitor::AcceptedClaim;
use pauli_submit::settlement::{SettlementUnits, publish_terminal};
use std::path::Path;

pub fn publish(claim: &AcceptedClaim) -> Result<()> {
    let raw = order::terminal();
    let evidence = VenueEvidence::offline(
        claim,
        200_000,
        200_100,
        raw["order"].clone(),
        raw["pages"].as_array().unwrap().clone(),
        raw["order"].clone(),
    )?;
    let units = SettlementUnits::from_claim(claim)?;
    let audit = publish_terminal(claim, &evidence, &units, terminal_directory(claim))?;
    assert!(audit.terminal_ready);
    Ok(())
}

pub fn record(root: &Path, claim: &AcceptedClaim) -> Result<()> {
    record_completion(claim, root.join("locks"), 200_200)?;
    Ok(())
}

pub fn verify(claim: &AcceptedClaim) -> Result<()> {
    let audit = recover_completion(claim)?;
    assert!(audit.terminal_ready);
    assert_eq!(audit.venue_status, "CANCELLED");
    assert_eq!(audit.unique_fills, 2);
    assert_eq!(audit.recovered_filled_lots, 1_000_000);
    assert_eq!(audit.recovered_value, "12.37495");
    assert_eq!(audit.recovered_commission, "0.003");
    Ok(())
}
