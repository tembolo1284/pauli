use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::thread;
use std::time::Duration;

use pauli_planck::{PaperPlan, PaperWriteOutcome, ReconciledBook};

use crate::contract::{CrashTerminalEvidence, prefix_receipt, verify_prefix, verify_terminal};
use crate::input::LabInput;
use crate::orders::{Role, WIRE_ID, register_order};
use crate::replay::recover_maker;
use crate::store::{ClientStore, LabResult, connect, invalid, require_ready};

const APPROVAL_TTL_MS: u64 = 30_000;
const PARK_SECONDS: u64 = 90;

fn write_new(directory: &Path, name: &str, contents: &str) -> LabResult<()> {
    let path = directory.join(name);

    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;

    file.write_all(contents.as_bytes())?;
    file.sync_all()?;

    File::open(directory)?.sync_all()?;

    Ok(())
}

fn read_small(directory: &Path, name: &str) -> LabResult<String> {
    let path = directory.join(name);

    let metadata = fs::symlink_metadata(&path)?;

    if !metadata.file_type().is_file() {
        return Err(invalid("expected a regular observation file").into());
    }

    let mut contents = String::new();

    File::open(path)?.take(8193).read_to_string(&mut contents)?;

    if contents.is_empty() || contents.len() > 8192 {
        return Err(invalid("invalid observation file size").into());
    }

    Ok(contents)
}

fn observed_order_id(root: &Path) -> LabResult<u64> {
    let contents = read_small(root, "venue-order-id")?;

    let order_id = contents.trim().parse::<u64>()?;

    if order_id == 0 {
        return Err(invalid("invalid market-data order identity").into());
    }

    Ok(order_id)
}

fn require_saved_claims(maker: &ClientStore, control: &ClientStore) -> LabResult<()> {
    if !maker.submissions.is_claimed(WIRE_ID) {
        return Err(invalid("maker submission claim is missing").into());
    }

    if maker.submissions.write_outcome(WIRE_ID) != Some(PaperWriteOutcome::WriteCompleted) {
        return Err(invalid("maker write outcome was not preserved").into());
    }

    if control.submissions.is_claimed(WIRE_ID)
        || control.submissions.write_outcome(WIRE_ID).is_some()
    {
        return Err(invalid("control client unexpectedly submitted an order").into());
    }

    if !maker.cancels.is_empty() || !control.cancels.is_empty() {
        return Err(invalid("unexpected explicit cancellation claim").into());
    }

    if maker.reports.checkpoint().epoch() != control.reports.checkpoint().epoch() {
        return Err(invalid("client stores belong to different venue epochs").into());
    }

    Ok(())
}

fn require_prefix_file(root: &Path) -> LabResult<()> {
    if read_small(root, "crash-prefix.receipt")? != prefix_receipt() {
        return Err(invalid("crash prefix receipt has changed").into());
    }

    if read_small(root, "ready-to-kill")? != "ready-to-kill\n" {
        return Err(invalid("invalid crash boundary marker").into());
    }

    Ok(())
}

/// The external laboratory will terminate this process only
/// after observing the resting maker order on market data.
pub fn park(input: &LabInput) -> LabResult<()> {
    let root = &input.state_dir;

    fs::create_dir(root)?;

    let mut maker = ClientStore::create(root, Role::Maker, input.endpoint, input.tokens[0])?;

    let control = ClientStore::create(root, Role::Taker, input.endpoint, input.tokens[1])?;

    register_order(&mut maker, Role::Maker)?;

    verify_prefix(&maker.messages(), &control.messages())?;

    let plan = PaperPlan::prepare(&maker.registry, &maker.reports, WIRE_ID, APPROVAL_TTL_MS)?;

    let confirmation = plan.confirmation();
    let approved = plan.approve(&confirmation)?;

    let mut session = connect(
        input.endpoint,
        &maker.ids,
        Some(maker.reports.checkpoint()),
        input.tokens[0],
    )?;

    require_ready(&session, 0)?;

    let result = session.submit_paper(
        &maker.registry,
        &maker.reports,
        &mut maker.submissions,
        approved,
    )?;

    if result.wire_client_id != WIRE_ID
        || result.outcome != PaperWriteOutcome::WriteCompleted
        || result.transport_error.is_some()
    {
        return Err(invalid("paper submission write did not complete").into());
    }

    result.persistence?;

    // Deliberately do not receive any venue reports.
    verify_prefix(&maker.messages(), &control.messages())?;

    require_saved_claims(&maker, &control)?;

    write_new(root, "crash-prefix.receipt", prefix_receipt())?;

    println!("Submission requests transmitted: 1");
    println!("Maker durable reports: 0");
    println!("Cancellation requests transmitted: 0");
    println!("Waiting for external process termination");

    std::io::stdout().flush()?;

    write_new(root, "ready-to-kill", "ready-to-kill\n")?;

    // Keep the TCP session alive. The launcher must kill
    // this process, not allow it to exit normally.
    thread::sleep(Duration::from_secs(PARK_SECONDS));

    drop(session);

    Err(invalid("external crash injection did not occur").into())
}

fn terminal_evidence(
    maker: &ClientStore,
    control: &ClientStore,
    venue_order_id: u64,
) -> LabResult<CrashTerminalEvidence> {
    require_saved_claims(maker, control)?;

    let evidence = verify_terminal(
        &maker.messages(),
        &control.messages(),
        WIRE_ID,
        venue_order_id,
    )?;

    ReconciledBook::rebuild(&maker.registry, &maker.reports)?;

    ReconciledBook::rebuild(&control.registry, &control.reports)?;

    Ok(evidence)
}

fn verify_control(input: &LabInput, control: &ClientStore) -> LabResult<()> {
    let session = connect(
        input.endpoint,
        &control.ids,
        Some(control.reports.checkpoint()),
        input.tokens[1],
    )?;

    require_ready(&session, 0)?;

    if session.checkpoint() != control.reports.checkpoint() {
        return Err(invalid("control session checkpoint changed").into());
    }

    Ok(())
}

pub fn recover(input: &LabInput) -> LabResult<()> {
    let root = &input.state_dir;

    require_prefix_file(root)?;

    let venue_order_id = observed_order_id(root)?;

    let mut maker = ClientStore::recover(root, Role::Maker)?;

    let control = ClientStore::recover(root, Role::Taker)?;

    verify_prefix(&maker.messages(), &control.messages())?;

    require_saved_claims(&maker, &control)?;

    {
        let mut session = connect(
            input.endpoint,
            &maker.ids,
            Some(maker.reports.checkpoint()),
            input.tokens[0],
        )?;

        let observation = recover_maker(&mut session, &mut maker.reports)?;

        println!(
            "Retained reports recovered: {}",
            observation.retained_reports,
        );

        println!("Live reports recovered: {}", observation.live_reports,);
    }

    verify_control(input, &control)?;

    let evidence = terminal_evidence(&maker, &control, venue_order_id)?;

    let receipt = evidence.receipt();

    write_new(root, "recovered.receipt", &receipt)?;

    print!("{receipt}");
    println!("Recovered submission requests: 0");
    println!("Recovered cancellation requests: 0");
    println!("PAPER CRASH RECOVERY PASSED");

    Ok(())
}

pub fn verify(input: &LabInput) -> LabResult<()> {
    let root = &input.state_dir;

    require_prefix_file(root)?;

    let venue_order_id = observed_order_id(root)?;

    let maker = ClientStore::recover(root, Role::Maker)?;

    let control = ClientStore::recover(root, Role::Taker)?;

    let evidence = terminal_evidence(&maker, &control, venue_order_id)?;

    {
        let session = connect(
            input.endpoint,
            &maker.ids,
            Some(maker.reports.checkpoint()),
            input.tokens[0],
        )?;

        require_ready(&session, WIRE_ID)?;

        if session.checkpoint() != maker.reports.checkpoint() {
            return Err(invalid("verification checkpoint changed").into());
        }
    }

    verify_control(input, &control)?;

    let receipt = evidence.receipt();

    if read_small(root, "recovered.receipt")? != receipt {
        return Err(invalid("independently reconstructed receipt differs").into());
    }

    write_new(root, "verified.receipt", &receipt)?;

    print!("{receipt}");
    println!("PAPER CRASH VERIFICATION PASSED");

    Ok(())
}
