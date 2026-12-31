//! Create-new, bounded, canonical fixture evidence. Recovery never repairs a torn file.
use super::Result;
use serde_json::Value;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
};

const MAX_BYTES: usize = 1_048_576;

pub(super) fn directory(path: &Path) -> Result<()> {
    if !fs::symlink_metadata(path)?.file_type().is_dir() {
        return Err("expected a regular fixture directory".into());
    }
    Ok(())
}

pub(super) fn regular(path: &Path) -> Result<()> {
    if !fs::symlink_metadata(path)?.file_type().is_file() {
        return Err("expected a regular evidence file".into());
    }
    Ok(())
}

fn sync_dir(path: &Path) -> Result<()> {
    directory(path)?;
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    Ok(())
}

pub(super) fn create(path: &Path) -> Result<()> {
    let parent = path.parent().ok_or("missing fixture parent")?;
    directory(parent)?;
    fs::create_dir(path)?;
    sync_dir(parent)
}

pub(super) fn sync(path: &Path) -> Result<()> {
    regular(path)?;
    File::open(path)?.sync_all()?;
    sync_dir(path.parent().ok_or("missing evidence parent")?)
}

pub(super) fn publish(path: &Path, value: &Value) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    if bytes.len() > MAX_BYTES {
        return Err("fixture evidence too large".into());
    }
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    sync_dir(path.parent().ok_or("missing evidence parent")?)
}

pub(super) fn load(path: &Path) -> Result<Value> {
    regular(path)?;
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BYTES {
        return Err("fixture evidence too large".into());
    }
    let value: Value = serde_json::from_slice(&bytes)?;
    if serde_json::to_vec_pretty(&value)? != bytes {
        return Err("noncanonical or incomplete fixture evidence".into());
    }
    Ok(value)
}
