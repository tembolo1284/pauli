use super::Result;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub fn directory(name: &str) -> Result<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    if std::env::current_dir()? != root
        || !name.starts_with("run-")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err("use the original checkout and exact wallet run name".into());
    }
    let dir = root.join("artifacts/coinbase-pilot-wallet").join(name);
    if dir.canonicalize()? != dir
        || !dir.is_dir()
        || !Path::new(".env_dev").symlink_metadata()?.is_file()
    {
        return Err("invalid run or credential path".into());
    }
    Ok(dir)
}

pub fn hash(value: &Value) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(value)?)))
}

pub fn save(dir: &Path, name: &str, body: &Value) -> Result<()> {
    let data = json!({"version":1, "sha256":hash(body)?, "body":body});
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut f = options.open(dir.join(name))?;
    f.write_all(&serde_json::to_vec_pretty(&data)?)?;
    f.sync_all()?;
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    Ok(())
}

pub fn load(dir: &Path, name: &str) -> Result<Value> {
    let path = dir.join(name);
    if !path.symlink_metadata()?.is_file() {
        return Err("regular session file required".into());
    }
    let mut data = Vec::new();
    File::open(path)?.take(1_048_577).read_to_end(&mut data)?;
    if data.len() > 1_048_576 {
        return Err("oversized session file".into());
    }
    let mut record: Value = serde_json::from_slice(&data)?;
    if record["version"] != 1 || record["sha256"] != hash(&record["body"])? {
        return Err("session checksum mismatch".into());
    }
    Ok(record["body"].take())
}
