//! Authenticated View-only timing.
//! No order-management operation.

#[cfg(feature = "live-trading")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use pauli_submit::live::{paths::pilot_paths, timing::measure};

    use pauli_submit::now_millis;
    use pauli_submit::pilot::PilotReview;

    use std::path::Path;

    let args: Vec<_> = std::env::args().skip(1).collect();

    let [mode, evidence] = args.as_slice() else {
        return Err("expected --measure-only PREVIEW_FILE".into());
    };

    if mode != "--measure-only" || !std::fs::symlink_metadata(evidence)?.is_file() {
        return Err("explicit timing mode and regular evidence required".into());
    }

    let state = Path::new("artifacts/coinbase-live");

    let (claims, locks) = pilot_paths(&state.join("claims"), &state.join("locks"))?;

    let review = PilotReview::load(evidence, "BTC-USD", "25.00", now_millis()?)?;

    let report = measure(&review, Path::new(".env_dev"), &claims, &locks)?;

    println!("{report:#}");

    Ok(())
}

#[cfg(not(feature = "live-trading"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    Err("pilot_timing requires the live-trading feature".into())
}
