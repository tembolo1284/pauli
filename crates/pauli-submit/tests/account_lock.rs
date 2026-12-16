use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use pauli_submit::account_lock::PortfolioLease;

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        loop {
            let number = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "pauli-portfolio-lock-{}-{number}",
                std::process::id()
            ));

            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }
                Err(error) => panic!("cannot create test directory: {error}"),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn same_portfolio_cannot_have_two_owners() {
    let scratch = Scratch::new();
    let first = PortfolioLease::acquire(&scratch.0, "portfolio-1").unwrap();

    assert!(PortfolioLease::acquire(&scratch.0, "portfolio-1").is_err());

    drop(first);

    assert!(PortfolioLease::acquire(&scratch.0, "portfolio-1").is_ok());
}

#[test]
fn different_portfolios_can_be_owned_independently() {
    let scratch = Scratch::new();

    let first = PortfolioLease::acquire(&scratch.0, "portfolio-1").unwrap();
    let second = PortfolioLease::acquire(&scratch.0, "portfolio-2").unwrap();

    drop((first, second));
}

#[test]
fn missing_lock_directory_is_not_created() {
    let scratch = Scratch::new();
    let missing = scratch.0.join("missing");

    assert!(PortfolioLease::acquire(&missing, "portfolio-1").is_err());
    assert!(!missing.exists());
}
