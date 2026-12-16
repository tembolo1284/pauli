//! Creates a standalone journal, closes it and continues after reopening.
//!
//! Pass a new file path. Do not use a checkpoint's journal.bin.

use std::error::Error;
use std::path::PathBuf;

use pauli_core::codec::decode;
use pauli_core::journal::{JournalWriter, read_records};

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args_os().skip(1);

    let path = arguments
        .next()
        .map(PathBuf::from)
        .ok_or("provide one new standalone journal path")?;

    if arguments.next().is_some() {
        return Err("expected exactly one journal path".into());
    }

    {
        let mut writer = JournalWriter::create(&path)?;

        writer.append(&decode(
            "P1|1|register|demo-client-1|CRYPTO:SPOT:BTC:USD|buy|100|limit|9000000|gtc",
        )?)?;

        writer.append(&decode("P1|2|event|demo-client-1|submission_started")?)?;

        println!("First session: sequence={}", writer.last_sequence());
    }

    {
        let (mut writer, records) = JournalWriter::open_existing(&path, 100)?;

        println!(
            "Reopened: records={} sequence={}",
            records.len(),
            writer.last_sequence(),
        );

        let competitor_rejected = JournalWriter::open_existing(&path, 100).is_err();

        println!("Competing writer rejected={competitor_rejected}");

        writer.append(&decode("P1|3|event|demo-client-1|submission_uncertain")?)?;

        println!("Continued: sequence={}", writer.last_sequence());
    }

    let records = read_records(&path, 100)?;

    println!("Final journal records={}", records.len());
    println!("Offline restart demonstration complete.");

    Ok(())
}
