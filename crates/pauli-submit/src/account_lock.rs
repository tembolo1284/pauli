//! Cooperative portfolio-level execution lock.
//!
//! All Pauli submitters must use the same durable lock directory.
//! Do not delete or replace lock files while processes are running.

use std::fs::{File, OpenOptions};
use std::path::Path;

use fs2::FileExt;
use serde_json::json;

use crate::{SubmitError, failure, hash_value};

#[derive(Debug)]
pub struct PortfolioLease {
    file: File,
    portfolio_id: String,
}

impl PortfolioLease {
    pub fn portfolio_id(&self) -> &str {
        &self.portfolio_id
    }

    pub fn acquire(directory: impl AsRef<Path>, portfolio_id: &str) -> Result<Self, SubmitError> {
        let directory = directory.as_ref();

        if !directory.is_dir() {
            return Err(failure("portfolio lock directory must already exist"));
        }

        if portfolio_id.is_empty() || portfolio_id.len() > 128 {
            return Err(failure("invalid portfolio lock identity"));
        }

        let scope = hash_value(&json!(["coinbase-spot", portfolio_id]))?;

        let path = directory.join(format!("{scope}.lock"));

        let mut options = OpenOptions::new();

        options.read(true).write(true).create(true).truncate(false);

        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }

        let file = options
            .open(path)
            .map_err(|error| failure(format!("cannot open portfolio lock: {error}")))?;

        FileExt::try_lock_exclusive(&file)
            .map_err(|_| failure("portfolio is already owned by another submitter"))?;

        file.sync_all()
            .map_err(|error| failure(format!("cannot synchronize lock: {error}")))?;

        #[cfg(unix)]
        File::open(directory)
            .and_then(|parent| parent.sync_all())
            .map_err(|error| failure(format!("cannot synchronize lock directory: {error}")))?;

        Ok(Self {
            file,
            portfolio_id: portfolio_id.to_owned(),
        })
    }
}

impl Drop for PortfolioLease {
    fn drop(&mut self) {
        // A concurrent fork can briefly retain a duplicate descriptor.
        // Explicitly release our lock rather than waiting for every
        // reference to the open file description to close.
        let _ = FileExt::unlock(&self.file);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static NEXT_ID: AtomicU64 = AtomicU64::new(0);

            loop {
                let n = NEXT_ID.fetch_add(1, Ordering::Relaxed);
                let path = std::env::temp_dir()
                    .join(format!("pauli-lease-drop-{}-{n}", std::process::id()));

                match fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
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
    fn lease_drop_releases_lock_even_with_duplicate_descriptor() {
        let scratch = Scratch::new();
        let lease = PortfolioLease::acquire(&scratch.0, "portfolio-1").unwrap();

        // Unix File::try_clone shares the same open file description.
        // It models a descriptor temporarily inherited during fork.
        let duplicate = lease.file.try_clone().unwrap();
        assert!(PortfolioLease::acquire(&scratch.0, "portfolio-1").is_err());

        drop(lease);

        let next = PortfolioLease::acquire(&scratch.0, "portfolio-1")
            .expect("released portfolio must be available despite duplicate descriptor");

        drop(duplicate);

        // Closing an old duplicate must not release the new owner.
        assert!(PortfolioLease::acquire(&scratch.0, "portfolio-1").is_err());
        drop(next);
        assert!(PortfolioLease::acquire(&scratch.0, "portfolio-1").is_ok());
    }
}
