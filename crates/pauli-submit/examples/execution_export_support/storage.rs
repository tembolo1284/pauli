//! Bounded local reads and
//! create-new export publication.

use std::error::Error;

use std::fs::{
    self,
    File,
    OpenOptions,
};

use std::io::{
    Read,
    Write,
};

use std::path::Path;

use serde_json::Value;

use sha2::{
    Digest,
    Sha256,
};

const MAX_BYTES: u64 =
    8 * 1024 * 1024;

pub fn bytes(
    path: &Path,
) -> Result<Vec<u8>, Box<dyn Error>> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(
            "regular file required".into(),
        );
    }

    let mut bytes = Vec::new();

    File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;

    if bytes.len() as u64 > MAX_BYTES {
        return Err(
            "file exceeds export size limit".into(),
        );
    }

    Ok(bytes)
}

pub fn verify_exact(
    path: &Path,
    expected: &Value,
) -> Result<(), Box<dyn Error>> {
    if bytes(path)?
        != serde_json::to_vec_pretty(expected)?
    {
        return Err(
            "export differs from reconstructed completion"
                .into(),
        );
    }

    Ok(())
}

pub fn hash(
    value: &Value,
) -> Result<String, Box<dyn Error>> {
    // Explicitly sort objects, including when
    // preserve_order is enabled elsewhere.

    let mut sorted = value.clone();

    sorted.sort_all_objects();

    Ok(
        sha(
            &serde_json::to_vec(&sorted)?,
        ),
    )
}

pub fn sha(bytes: &[u8]) -> String {
    format!(
        "{:x}",
        Sha256::digest(bytes),
    )
}

pub fn save_new(
    path: &Path,
    value: &Value,
) -> Result<(), Box<dyn Error>> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or("explicit output directory required")?;

    if !parent.is_dir() {
        return Err(
            "output directory must exist".into(),
        );
    }

    let payload =
        serde_json::to_vec_pretty(value)?;

    if payload.len() as u64 > MAX_BYTES {
        return Err(
            "export exceeds file size limit".into(),
        );
    }

    let mut options = OpenOptions::new();

    options
        .write(true)
        .create_new(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        options.mode(0o600);
    }

    let mut file = options.open(path)?;

    file.write_all(&payload)?;

    file.sync_all()?;

    #[cfg(unix)]
    File::open(parent)?.sync_all()?;

    Ok(())
}

#[cfg(test)]
#[path = "storage/tests.rs"]
mod tests;
