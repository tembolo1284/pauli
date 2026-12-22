//! Offline lookup using the original approval even after expiry.

#[path = "pilot_locate_support/lookup.rs"]
mod lookup;

use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();

    let [approval] = args.as_slice() else {
        return Err("expected one original approved.json path".into());
    };

    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;

    let state = root.join("artifacts/coinbase-live");

    let report = lookup::locate(Path::new(approval), &state)?;

    println!("{report:#}");

    Ok(())
}
