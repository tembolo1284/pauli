//! Real-engine paper scenario.
//!
//! The only automatic approvals here are for the fixed,
//! fictional local experiment. They are not riskrt approvals
//! and cannot authorize a Coinbase order.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;

use pauli_planck::{
    CancelPlan, OrderRegistry, PaperClaims, PaperPlan, PaperWriteOutcome, ReconciledBook,
    ReportJournal, TcpSession, inspect_cancel,
};

use super::contract::{
    CANCEL_LOTS, TAKER_LOTS, TerminalEvidence, verify_maker_working, verify_partial,
    verify_terminal,
};

use super::input::LabInput;

use super::orders::{Role, WIRE_ID, register_order};

use super::store::{ClientStore, LabResult, connect, invalid, receive_report, require_ready};

const APPROVAL_LIFETIME_MS: u64 = 30_000;

fn submit(
    session: &mut TcpSession<'_>,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    claims: &mut PaperClaims,
) -> LabResult<()> {
    let plan = PaperPlan::prepare(registry, reports, WIRE_ID, APPROVAL_LIFETIME_MS)?;

    // This is synthetic authorization for the fixed paper
    // fixture, not an operator approval for live execution.
    let confirmation = plan.confirmation();
    let approved = plan.approve(&confirmation)?;

    let result = session.submit_paper(registry, reports, claims, approved)?;

    println!("Submission write outcome: {:?}", result.outcome,);

    if let Some(error) = &result.transport_error {
        eprintln!("Submission transport error: {error}");
    }

    // Preserve/report the observed result before checking
    // whether persistence succeeded.
    result.persistence?;

    if result.wire_client_id != WIRE_ID || result.outcome != PaperWriteOutcome::WriteCompleted {
        return Err(invalid("paper submission did not complete its local write").into());
    }

    // WriteCompleted is not venue acceptance or a fill.
    // Those must come from subsequent durable observations.
    Ok(())
}

fn write_receipt(root: &Path, filename: &str, evidence: TerminalEvidence) -> LabResult<()> {
    let destination = root.join(filename);

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;

    file.write_all(evidence.receipt().as_bytes())?;
    file.sync_all()?;

    // The laboratory is intended for Linux/WSL.
    File::open(root)?.sync_all()?;

    Ok(())
}

fn validate_terminal_state(
    maker: &ClientStore,
    taker: &ClientStore,
) -> LabResult<TerminalEvidence> {
    if maker.reports.checkpoint().epoch() != taker.reports.checkpoint().epoch() {
        return Err(invalid("clients belong to different venue epochs").into());
    }

    // Rebuild both Pauli lifecycle states independently
    // from the durable registry and report histories.
    let _ = ReconciledBook::rebuild(&maker.registry, &maker.reports)?;

    let _ = ReconciledBook::rebuild(&taker.registry, &taker.reports)?;

    for client in [maker, taker] {
        if !client.submissions.is_claimed(WIRE_ID)
            || client.submissions.write_outcome(WIRE_ID) != Some(PaperWriteOutcome::WriteCompleted)
        {
            return Err(invalid("missing durable submission claim or write outcome").into());
        }
    }

    // Independently cross-check the two clients' venue
    // observations. This includes the common match ID.
    let evidence = verify_terminal(&maker.messages(), &taker.messages(), WIRE_ID, WIRE_ID)?;

    let cancellation = inspect_cancel(
        &maker.cancels,
        &maker.submissions,
        &maker.registry,
        &maker.reports,
        evidence.trade.maker_order_id,
    )?;

    if !cancellation.order_is_terminal()
        || !cancellation.cancellation_confirmed()
        || cancellation.wire_client_id != WIRE_ID
        || cancellation.venue_order_id != evidence.trade.maker_order_id
        || cancellation.observed_open_at_approval != u64::from(CANCEL_LOTS)
        || cancellation.local_write_outcome != Some(PaperWriteOutcome::WriteCompleted)
        || cancellation.filled_lots != u64::from(TAKER_LOTS)
        || cancellation.cancelled_lots != u64::from(CANCEL_LOTS)
        || cancellation.open_lots != Some(0)
    {
        return Err(
            invalid("durable cancellation inspection disagrees with venue evidence").into(),
        );
    }

    Ok(evidence)
}

pub fn execute(input: &LabInput) -> LabResult<()> {
    // A second execute invocation must fail rather than
    // reopening or replacing an existing experiment.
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
        return Err(invalid("initial client venue epochs disagree").into());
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

    // 1. Submit the maker's 10-lot fictional buy order.
    submit(
        &mut maker_session,
        &maker.registry,
        &maker.reports,
        &mut maker.submissions,
    )?;

    receive_report(&mut maker_session, &mut maker.reports)?;

    let maker_order_id = verify_maker_working(&maker.messages(), WIRE_ID)?;

    println!("Maker accepted: {maker_order_id}");

    // 2. Submit the taker's 4-lot fictional sell order.
    //
    // This crosses the already accepted resting maker.
    submit(
        &mut taker_session,
        &taker.registry,
        &taker.reports,
        &mut taker.submissions,
    )?;

    // The taker receives acceptance followed by execution.
    receive_report(&mut taker_session, &mut taker.reports)?;

    receive_report(&mut taker_session, &mut taker.reports)?;

    // The maker receives its partial execution.
    receive_report(&mut maker_session, &mut maker.reports)?;

    let trade = verify_partial(&maker.messages(), &taker.messages(), WIRE_ID, WIRE_ID)?;

    if trade.maker_order_id != maker_order_id {
        return Err(invalid("maker venue order identity changed").into());
    }

    println!("Matched trade: {}", trade.match_id);
    println!("Executed lots: {}", trade.filled_lots);
    println!("Execution price ticks: {}", trade.price_ticks);

    // 3. Prepare a cancellation using the persisted
    // acceptance and partial execution.
    let plan = CancelPlan::prepare(
        &maker.submissions,
        &maker.registry,
        &maker.reports,
        WIRE_ID,
        APPROVAL_LIFETIME_MS,
    )?;

    let confirmation = plan.confirmation();
    let approved = plan.approve(&confirmation)?;

    // The existing cancellation claims machinery persists
    // the cancellation intent before transmission.
    let result = maker_session.cancel_paper(
        &maker.registry,
        &maker.reports,
        &maker.submissions,
        &mut maker.cancels,
        approved,
    )?;

    println!("Cancellation write outcome: {:?}", result.outcome,);

    if let Some(error) = &result.transport_error {
        eprintln!("Cancellation transport error: {error}");
    }

    result.persistence?;

    if result.wire_client_id != WIRE_ID
        || result.venue_order_id != maker_order_id
        || result.outcome != PaperWriteOutcome::WriteCompleted
    {
        return Err(invalid("unexpected cancellation transmission outcome").into());
    }

    // The write is not confirmation. Receive and persist
    // the actual venue cancellation report.
    receive_report(&mut maker_session, &mut maker.reports)?;

    let evidence = validate_terminal_state(&maker, &taker)?;

    // Terminal evidence is complete before we deliberately
    // close the sessions.
    maker_session.close();
    taker_session.close();

    write_receipt(&input.state_dir, "executed.receipt", evidence)?;

    print!("{}", evidence.receipt());

    println!("Submission requests transmitted: 2");
    println!("Cancellation requests transmitted: 1");
    println!("PAPER EXECUTION PASSED");

    Ok(())
}

pub fn recover(input: &LabInput) -> LabResult<()> {
    // This branch never allocates a client order ID, prepares
    // an approval, creates a claim or submits an order.
    if !fs::symlink_metadata(&input.state_dir)?.is_dir() {
        return Err(invalid("invalid recovered experiment directory").into());
    }

    let maker = ClientStore::recover(&input.state_dir, Role::Maker)?;

    let taker = ClientStore::recover(&input.state_dir, Role::Taker)?;

    let evidence = validate_terminal_state(&maker, &taker)?;

    let original = fs::read_to_string(input.state_dir.join("executed.receipt"))?;

    if original != evidence.receipt() {
        return Err(invalid("recovered economics disagree with execution receipt").into());
    }

    // Verify the actual venue accepts both recovered report
    // checkpoints in the same epoch.
    //
    // A pending replay or unexpected additional report
    // boundary fails this completed-scenario experiment.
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

    require_ready(&maker_session, WIRE_ID)?;
    require_ready(&taker_session, WIRE_ID)?;

    if maker_session.checkpoint() != maker.reports.checkpoint()
        || taker_session.checkpoint() != taker.reports.checkpoint()
    {
        return Err(invalid("venue resume checkpoint differs from recovered checkpoint").into());
    }

    maker_session.close();
    taker_session.close();

    write_receipt(&input.state_dir, "recovered.receipt", evidence)?;

    print!("{}", evidence.receipt());

    println!("Both five-journal stores recovered: true");
    println!("Execution receipt unchanged: true");
    println!("Same-epoch venue resume verified: true");
    println!("Submission requests transmitted: 0");
    println!("Cancellation requests transmitted: 0");
    println!("PAPER RECOVERY PASSED");

    Ok(())
}
