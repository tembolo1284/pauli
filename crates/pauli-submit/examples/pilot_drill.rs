//! Offline child-process interruptions. Each worker owns fresh fictional state.
#[path = "pilot_drill_support/cancel.rs"]
mod cancel;
#[path = "pilot_drill_support/cases.rs"]
mod cases;
#[path = "pilot_drill_support/order.rs"]
mod order;
#[path = "pilot_drill_support/recover.rs"]
mod recover;
#[path = "pilot_drill_support/settle.rs"]
mod settle;
#[path = "pilot_drill_support/submit.rs"]
mod submit;

use cases::{CASES, Case};
use std::{env, fs, path::Path, process::Command};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const INTERRUPTED: i32 = 86;

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [flag, name, dir] if flag == "--worker" => {
            let case = CASES
                .into_iter()
                .find(|c| c.name() == name)
                .ok_or("bad case")?;
            let root = Path::new(dir);
            fs::create_dir(root)?;
            submit::run(root, case)
        }
        [flag, dir] if flag == "--offline" => {
            let root = Path::new(dir);
            fs::create_dir(root)?;
            let mut reports = Vec::new();
            for case in CASES {
                let state = root.join(case.name());
                let status = Command::new(env::current_exe()?)
                    .args(["--worker", case.name()])
                    .arg(&state)
                    .status()?;
                if status.code() != Some(case.exit_code()) {
                    return Err(format!("{} unexpected worker exit {status}", case.name()).into());
                }
                reports.push(recover::check(&state, case)?);
            }
            println!(
                "{:#}",
                serde_json::json!({
                    "version": 1, "mode": "OfflineOnly", "cases": reports,
                    "live_authorization": false, "venue_requests": 0
                })
            );
            Ok(())
        }
        _ => Err("expected --offline NEW_DIRECTORY".into()),
    }
}
