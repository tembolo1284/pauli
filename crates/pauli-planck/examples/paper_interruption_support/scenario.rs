//! Three-process interrupted-execution experiment.
//!
//! Phase one deliberately leaves maker reports unread.
//! Phase two recovers them from the venue.
//! Phase three independently verifies the terminal state.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;

use pauli_planck::{
    OrderRegistry, PaperClaims, PaperPlan, PaperWriteOutcome, ReconciledBook, ReportJournal,
    TcpSession,
};

use crate::contract::{TerminalEvidence, verify_maker_working};

use crate::input::LabInput;

use crate::orders::{Role, WIRE_ID, register_order};

use crate::store::{ClientStore, LabResult, connect, invalid, receive_report, require_ready};

use super::contract::{terminal_receipt, verify_disconnected, verify_interrupted};

use super::replay::recover_maker;

const APPROVAL_LIFETIME_MS: u64 = 30_000;

fn submit_once(
    session: &mut TcpSession<'_>,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    claims: &mut PaperClaims,
) -> LabResult<()> {
    let plan = PaperPlan::prepare(registry, reports, WIRE_ID, APPROVAL_LIFETIME_MS)?;

    // Synthetic authorization for this fixed, isolated
    // paper experiment only.
    let confirmation = plan.confirmation();
    let approved = plan.approve(&confirmation)?;

    let result = session.submit_paper(registry, reports, claims, approved)?;

    println!("Submission write outcome: {:?}", result.outcome,);

    if let Some(error) = &result.transport_error {
        eprintln!("Submission transport error: {error}");
    }

    result.persistence?;

    if result.wire_client_id != WIRE_ID || result.outcome != PaperWriteOutcome::WriteCompleted {
        return Err(invalid("unexpected submission outcome").into());
    }

    Ok(())
}

fn write_receipt(root: &Path, filename: &str, contents: &str) -> LabResult<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(root.join(filename))?;

    file.write_all(contents.as_bytes())?;
    file.sync_all()?;

    File::open(root)?.sync_all()?;

    Ok(())
}

fn require_receipt(root: &Path, filename: &str, expected: &str) -> LabResult<()> {
    let actual = fs::read_to_string(root.join(filename))?;

    if actual != expected {
        return Err(invalid("saved experiment receipt disagrees with durable evidence").into());
    }

    Ok(())
}

fn validate_stores(maker: &ClientStore, taker: &ClientStore) -> LabResult<()> {
    if maker.reports.checkpoint().epoch() != taker.reports.checkpoint().epoch() {
        return Err(invalid("client venue epochs disagree").into());
    }

    for client in [maker, taker] {
        let _ = ReconciledBook::rebuild(&client.registry, &client.reports)?;

        if !client.submissions.is_claimed(WIRE_ID)
            || client.submissions.write_outcome(WIRE_ID) != Some(PaperWriteOutcome::WriteCompleted)
        {
            return Err(invalid("missing durable submission evidence").into());
        }

        // No explicit cancellation requests belong to
        // this experiment. Disconnect cancellation is
        // observed from the venue instead.
        if !client.cancels.is_empty() {
            return Err(invalid("unexpected explicit cancellation claim").into());
        }
    }

    Ok(())
}

fn final_evidence(
    root: &Path,
    maker: &ClientStore,
    taker: &ClientStore,
) -> LabResult<TerminalEvidence> {
    validate_stores(maker, taker)?;

    let maker_messages = maker.messages();
    let taker_messages = taker.messages();

    let evidence = verify_disconnected(&maker_messages, &taker_messages, WIRE_ID, WIRE_ID)?;

    // Reconstruct the original interruption boundary
    // from the prefix of the final durable history.
    let prefix = verify_interrupted(&maker_messages[..1], &taker_messages, WIRE_ID, WIRE_ID)?;

    require_receipt(root, "interrupted.receipt", &prefix.receipt())?;

    if prefix.expected_trade != evidence.trade {
        return Err(invalid("recovered match disagrees with original prefix").into());
    }

    Ok(evidence)
}

fn require_resume_checkpoint(session: &TcpSession<'_>, reports: &ReportJournal) -> LabResult<()> {
    require_ready(session, WIRE_ID)?;

    if session.checkpoint() != reports.checkpoint() {
        return Err(invalid("venue and durable resume checkpoints disagree").into());
    }

    Ok(())
}

/// Phase one: establish the trade, but deliberately leave
/// the maker's execution report unread.
pub fn interrupt(input: &LabInput) -> LabResult<()> {
    fs::create_dir(&input.state_dir)?;

    let mut maker = ClientStore::create(
        &input.state_dir,
        Role::Maker,
        input.endpoint,
        input.tokens[0],
    )?;

    let mut taker = ClientStore::create(
        &input.state_dir,
        Role::Taker,
        input.endpoint,
        input.tokens[1],
    )?;

    if maker.reports.checkpoint().epoch() != taker.reports.checkpoint().epoch() {
        return Err(invalid("initial venue epochs disagree").into());
    }

    register_order(&mut maker, Role::Maker)?;
    register_order(&mut taker, Role::Taker)?;

    let mut maker_session = connect(
        input.endpoint,
        &maker.ids,
        Some(maker.reports.checkpoint()),
        input.tokens[0],
    )?;

    let mut taker_session = connect(
        input.endpoint,
        &taker.ids,
        Some(taker.reports.checkpoint()),
        input.tokens[1],
    )?;

    require_ready(&maker_session, 0)?;
    require_ready(&taker_session, 0)?;

    // First submit the maker and persist its acceptance.
    submit_once(
        &mut maker_session,
        &maker.registry,
        &maker.reports,
        &mut maker.submissions,
    )?;

    receive_report(&mut maker_session, &mut maker.reports)?;

    let maker_order_id = verify_maker_working(&maker.messages(), WIRE_ID)?;

    println!("Maker accepted: {maker_order_id}");

    // The crossing taker executes four lots.
    submit_once(
        &mut taker_session,
        &taker.registry,
        &taker.reports,
        &mut taker.submissions,
    )?;

    receive_report(&mut taker_session, &mut taker.reports)?;

    receive_report(&mut taker_session, &mut taker.reports)?;

    // IMPORTANT:
    //
    // Do not receive another report from maker_session.
    //
    // The maker's durable report journal must contain
    // acceptance only, even though the taker has already
    // received its execution.
    validate_stores(&maker, &taker)?;

    let evidence = verify_interrupted(&maker.messages(), &taker.messages(), WIRE_ID, WIRE_ID)?;

    let receipt = evidence.receipt();

    write_receipt(&input.state_dir, "interrupted.receipt", &receipt)?;

    print!("{receipt}");

    // Deliberately close while the maker's remaining
    // six lots are still working at the venue.
    //
    // Planck's disconnect policy removes them.
    maker_session.close();
    taker_session.close();

    println!("Deliberate maker interruption: true");
    println!("Submission requests transmitted: 2");
    println!("Cancellation requests transmitted: 0");
    println!("PAPER INTERRUPTION PASSED");

    Ok(())
}

/// Phase two: recover the missing maker execution and
/// disconnect cancellation without retransmitting.
pub fn recover(input: &LabInput) -> LabResult<()> {
    let mut maker = ClientStore::recover(&input.state_dir, Role::Maker)?;

    let taker = ClientStore::recover(&input.state_dir, Role::Taker)?;

    validate_stores(&maker, &taker)?;

    let prefix = verify_interrupted(&maker.messages(), &taker.messages(), WIRE_ID, WIRE_ID)?;

    require_receipt(&input.state_dir, "interrupted.receipt", &prefix.receipt())?;

    let mut maker_session = connect(
        input.endpoint,
        &maker.ids,
        Some(maker.reports.checkpoint()),
        input.tokens[0],
    )?;

    let mut taker_session = connect(
        input.endpoint,
        &taker.ids,
        Some(taker.reports.checkpoint()),
        input.tokens[1],
    )?;

    require_resume_checkpoint(&taker_session, &taker.reports)?;

    let observation = recover_maker(&mut maker_session, &mut maker.reports)?;

    let evidence = final_evidence(&input.state_dir, &maker, &taker)?;

    require_resume_checkpoint(&maker_session, &maker.reports)?;

    maker_session.close();
    taker_session.close();

    let receipt = terminal_receipt(evidence);

    write_receipt(&input.state_dir, "recovered.receipt", &receipt)?;

    print!("{receipt}");

    println!(
        "Retained reports recovered: {}",
        observation.retained_reports,
    );

    println!(
        "Additional live reports observed: {}",
        observation.live_reports,
    );

    println!("Maker durable reports: 3");
    println!("Taker durable reports: 2");
    println!("Explicit cancellation claims: 0");
    println!("Submission requests transmitted: 0");
    println!("Cancellation requests transmitted: 0");
    println!("MISSING REPORT RECOVERY PASSED");

    Ok(())
}

/// Phase three: independently recover the completed state.
///
/// No new report is expected, and no execution mutation
/// is permitted in this verification stage.
pub fn verify(input: &LabInput) -> LabResult<()> {
    let maker = ClientStore::recover(&input.state_dir, Role::Maker)?;

    let taker = ClientStore::recover(&input.state_dir, Role::Taker)?;

    let evidence = final_evidence(&input.state_dir, &maker, &taker)?;

    let receipt = terminal_receipt(evidence);

    require_receipt(&input.state_dir, "recovered.receipt", &receipt)?;

    let mut maker_session = connect(
        input.endpoint,
        &maker.ids,
        Some(maker.reports.checkpoint()),
        input.tokens[0],
    )?;

    let mut taker_session = connect(
        input.endpoint,
        &taker.ids,
        Some(taker.reports.checkpoint()),
        input.tokens[1],
    )?;

    require_resume_checkpoint(&maker_session, &maker.reports)?;

    require_resume_checkpoint(&taker_session, &taker.reports)?;

    maker_session.close();
    taker_session.close();

    write_receipt(&input.state_dir, "verified.receipt", &receipt)?;

    print!("{receipt}");

    println!("Both recovered stores verified: true");
    println!("Recovered receipt unchanged: true");
    println!("Pending venue reports: 0");
    println!("Explicit cancellation claims: 0");
    println!("Submission requests transmitted: 0");
    println!("Cancellation requests transmitted: 0");
    println!("INDEPENDENT RECOVERY VERIFICATION PASSED");

    Ok(())
}
