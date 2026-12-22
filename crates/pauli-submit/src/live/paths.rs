//! Existing state directories on a trusted, stable local filesystem.

use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::{SubmitError, failure};

fn directory(path: &Path, label: &str) -> Result<PathBuf, SubmitError> {
    if path.as_os_str().is_empty() || path.components().any(|c| c == Component::ParentDir) {
        return Err(failure(format!("invalid {label} path")));
    }

    let absolute = std::path::absolute(path).map_err(|_| failure("cannot resolve state path"))?;

    let real =
        fs::canonicalize(&absolute).map_err(|_| failure(format!("{label} must already exist")))?;

    if real != absolute || !real.is_dir() {
        return Err(failure(format!(
            "{label} must be a directory without symlinks"
        )));
    }

    Ok(real)
}

pub fn checked_paths(claims: &Path, locks: &Path) -> Result<(PathBuf, PathBuf), SubmitError> {
    let claims = directory(claims, "claim directory")?;

    let locks = directory(locks, "lock directory")?;

    if claims.starts_with(&locks) || locks.starts_with(&claims) {
        return Err(failure(
            "claim and lock directories must be distinct and independent",
        ));
    }

    Ok((claims, locks))
}

/// The pilot CLI and post-trade diagnostics use the same repository state.
pub fn pilot_paths(claims: &Path, locks: &Path) -> Result<(PathBuf, PathBuf), SubmitError> {
    let pair = checked_paths(claims, locks)?;

    let root = fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .map_err(|_| failure("cannot locate Pauli checkout"))?;

    let live = root.join("artifacts/coinbase-live");

    if pair.0 != live.join("claims") || pair.1 != live.join("locks") {
        return Err(failure(
            "expected this checkout's coinbase-live claims and locks",
        ));
    }

    Ok(pair)
}
