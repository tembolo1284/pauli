use std::error::Error;
use std::fs;
use std::num::NonZeroU16;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use pauli_core::ClientOrderId;
use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, ScopedClientOrderId, VenueId};

use pauli_planck::{ClientIds, ReportCursor, ReportJournal};

use planck_wire::{
    CancelReason, Canceled, Executed, Liquidity, LoginAccepted, OrderAccepted, VenueMessage,
};

fn main() -> Result<(), Box<dyn Error>> {
    let directory = artifact_directory()?;

    let client_path = directory.join("client-ids.journal");

    let report_path = directory.join("reports.journal");

    let scope = ExecutionScope::new(
        VenueId::Planck,
        ExecutionEnvironment::OfflineSimulation,
        "planck-recovery-demo",
        "demo-account",
        "demo-portfolio",
    )?;

    let client_id = NonZeroU16::new(7).unwrap();

    let key = ScopedClientOrderId::new(scope.clone(), ClientOrderId::new("paper-order-001")?);

    let mut ids = ClientIds::create(&client_path, scope.clone(), client_id)?;

    let initial_login = LoginAccepted {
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

    let mut cursor = ReportCursor::from_login(&ids, None, initial_login)?;

    let mut journal = ReportJournal::create(&report_path, &ids, cursor.checkpoint())?;

    let wire_id = ids.allocate(&key)?;

    println!("Pauli Planck report recovery");
    println!("Mode: offline simulation");
    println!("Artifacts: {}", directory.display());
    println!("Internal order ID: {}", key.client_order_id());
    println!("Allocated wire order ID: {wire_id}");

    let messages = [
        VenueMessage::OrderAccepted(OrderAccepted {
            client_order_id: wire_id.get(),
            order_id: 55,
            timestamp: 1000,
        }),
        VenueMessage::Executed(Executed {
            liquidity: Liquidity::Maker,
            order_id: 55,
            match_id: 99,
            price: 10_004,
            qty: 4,
            leaves: 6,
            timestamp: 2000,
        }),
        VenueMessage::Canceled(Canceled {
            reason: CancelReason::UserRequested,
            order_id: 55,
            qty: 6,
            timestamp: 3000,
        }),
    ];

    for message in messages {
        let sequence = cursor.observe(message, |current, report, next| {
            journal.append(current, report, next)
        })?;

        println!(
            "Persisted report {}: {:?}",
            sequence.expect("numbered report"),
            message.msg_type()
        );
    }

    assert_eq!(journal.reports().len(), 3);

    assert_eq!(journal.checkpoint().next_report().get(), 4);

    assert_eq!(cursor.checkpoint(), journal.checkpoint());

    println!(
        "Next report before restart: {}",
        journal.checkpoint().next_report()
    );

    drop(journal);
    drop(ids);

    println!("Recovering durable state...");

    let recovered_ids = ClientIds::recover(&client_path, scope, client_id)?;

    let recovered_journal = ReportJournal::recover(&report_path, &recovered_ids)?;

    assert_eq!(recovered_ids.lookup(&key)?, Some(wire_id));

    assert_eq!(recovered_journal.reports().len(), 3);

    for (record, expected) in recovered_journal.reports().iter().zip(messages) {
        assert_eq!(record.message, expected);
    }

    let resume_login = LoginAccepted {
        session_id: 7,
        idle_timeout_ms: 3000,
        epoch: 100,
        next_report: 4,
        live_from: 4,
        last_client_order_id: wire_id.get(),
        venue: planck_wire::VenueId {
            history_high: 1,
            history_low: 2,
            generation: 1,
        },
    };

    let recovered_cursor = ReportCursor::from_login(
        &recovered_ids,
        Some(recovered_journal.checkpoint()),
        resume_login,
    )?;

    assert!(recovered_cursor.replay_complete());

    println!(
        "Recovered wire order ID: {}",
        recovered_ids.lookup(&key)?.unwrap()
    );

    println!(
        "Recovered report count: {}",
        recovered_journal.reports().len()
    );

    println!(
        "Next report after restart: {}",
        recovered_cursor.checkpoint().next_report()
    );

    println!("Replay complete: {}", recovered_cursor.replay_complete());

    println!("Report recovery: PASSED");
    println!("No network connection was established.");
    println!("No order was submitted.");

    Ok(())
}

fn artifact_directory() -> Result<PathBuf, Box<dyn Error>> {
    let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();

    let root = PathBuf::from("artifacts/planck-report-recovery");

    fs::create_dir_all(&root)?;

    let directory = root.join(format!("{}-{time}", std::process::id(),));

    fs::create_dir(&directory)?;

    Ok(directory)
}
