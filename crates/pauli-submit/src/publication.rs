//! Publish complete JSON records without replacing an existing path.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::{MAX_FILE_BYTES, SubmitError, failure};
use serde_json::Value;

#[cfg(test)]
mod tests;

pub(crate) fn write_new(path: &Path, value: &Value) -> Result<(), SubmitError> {
    let bytes =
        serde_json::to_vec_pretty(value).map_err(|_| failure("cannot encode output file"))?;

    if bytes.len() > MAX_FILE_BYTES {
        return Err(failure("output file exceeds size limit"));
    }

    publish(path, |file| file.write_all(&bytes))
        .map_err(|e| failure(format!("cannot publish output file: {e}")))
}

fn stage(path: &Path) -> io::Result<(PathBuf, File)> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    let mut options = OpenOptions::new();

    options.write(true).create_new(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        options.mode(0o600);
    }

    // A crash can leave a staging name.
    // Never reuse or remove someone else's.
    for _ in 0..128 {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);

        let tmp = path.with_file_name(format!(".pauli-{}-{n}.tmp", std::process::id()));

        if tmp.file_name() == path.file_name() {
            continue;
        }

        match options.open(&tmp) {
            Ok(file) => return Ok((tmp, file)),

            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,

            Err(e) => return Err(e),
        }
    }

    Err(io::Error::other("no free staging name"))
}

fn publish(path: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    if path.file_name().is_none() {
        return Err(io::Error::other("missing output filename"));
    }

    #[cfg(unix)]
    let directory = File::open(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )?;

    let (tmp, mut file) = stage(path)?;

    let ready = write(&mut file).and_then(|()| file.sync_all());

    drop(file);

    // Hard linking within the directory publishes atomically and refuses
    // an occupied destination. A plain rename could replace a prior record.
    let published = ready.and_then(|()| fs::hard_link(&tmp, path));

    let cleanup = fs::remove_file(&tmp);

    published?;

    #[cfg(unix)]
    directory.sync_all()?;

    cleanup
}
