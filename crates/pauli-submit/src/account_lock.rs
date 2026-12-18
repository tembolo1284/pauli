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
    _file: File,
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
            _file: file,
            portfolio_id: portfolio_id.to_owned(),
        })
    }
}
