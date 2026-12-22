//! Offline handoff of one verified terminal execution.
//!
//! export ATTEMPT LOCK_DIR NEW_JSON
//! verify ATTEMPT LOCK_DIR SAVED_JSON

#[path = "execution_export_support/normalize.rs"]
mod normalize;

#[path = "execution_export_support/schema.rs"]
mod schema;

#[path = "execution_export_support/source.rs"]
mod source;

#[path = "execution_export_support/storage.rs"]
mod storage;

use std::error::Error;
use std::path::Path;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> =
        std::env::args().skip(1).collect();

    let [action, attempt, locks, output] =
        args.as_slice()
    else {
        return Err(
            "expected export or verify ATTEMPT \
             LOCK_DIR JSON_FILE"
                .into(),
        );
    };

    if !matches!(
        action.as_str(),
        "export" | "verify"
    ) {
        return Err(
            "unknown export operation".into(),
        );
    }

    let source = source::CompletedSource::load(
        Path::new(attempt),
        Path::new(locks),
    )?;

    let path = Path::new(output);

    source.check_destination(path)?;

    let expected = schema::envelope(
        source.body()?,
    )?;

    if action == "export" {
        storage::save_new(
            path,
            &expected,
        )?;
    } else {
        storage::verify_exact(
            path,
            &expected,
        )?;
    }

    println!(
        "Execution export {action} succeeded: {}",
        path.display(),
    );

    println!(
        "Offline only; no accounting posting \
         or trading authorization."
    );

    Ok(())
}
