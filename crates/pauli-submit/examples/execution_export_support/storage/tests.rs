use super::*;

use serde_json::json;

use std::sync::atomic::{
    AtomicU64,
    Ordering,
};

static NEXT: AtomicU64 =
    AtomicU64::new(0);

struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new() -> Self {
        loop {
            let path = std::env::temp_dir().join(
                format!(
                    "pauli-export-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(
                        1,
                        Ordering::Relaxed,
                    ),
                ),
            );

            match fs::create_dir(&path) {
                Ok(()) => return Self(path),

                Err(e)
                    if e.kind()
                        == std::io::ErrorKind::AlreadyExists =>
                {
                    continue;
                }

                Err(e) => {
                    panic!("scratch: {e}");
                }
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(
            &self.0,
        );
    }
}

#[test]
fn create_new_and_round_trip() {
    let scratch = Scratch::new();

    let path = scratch
        .0
        .join("export.json");

    let value = json!({
        "version": 1,
        "value": "0.01"
    });

    save_new(
        &path,
        &value,
    )
    .unwrap();

    verify_exact(
        &path,
        &value,
    )
    .unwrap();

    assert!(
        save_new(
            &path,
            &json!(null),
        )
        .is_err()
    );

    verify_exact(
        &path,
        &value,
    )
    .unwrap();
}

#[test]
fn canonical_hash_ignores_object_insertion_order() {
    assert_eq!(
        hash(
            &json!({
                "b": 2,
                "a": {
                    "d": 4,
                    "c": 3
                }
            }),
        )
        .unwrap(),

        hash(
            &json!({
                "a": {
                    "c": 3,
                    "d": 4
                },
                "b": 2
            }),
        )
        .unwrap(),
    );

    assert_ne!(
        hash(
            &json!(["a", "b"]),
        )
        .unwrap(),

        hash(
            &json!(["b", "a"]),
        )
        .unwrap(),
    );
}

#[cfg(unix)]
#[test]
fn symlink_is_not_a_regular_export() {
    let scratch = Scratch::new();

    let path = scratch
        .0
        .join("export.json");

    save_new(
        &path,
        &json!({
            "version": 1
        }),
    )
    .unwrap();

    let alias = scratch
        .0
        .join("alias.json");

    std::os::unix::fs::symlink(
        &path,
        &alias,
    )
    .unwrap();

    assert!(
        verify_exact(
            &alias,
            &json!({
                "version": 1
            }),
        )
        .is_err()
    );

    assert!(
        save_new(
            &alias,
            &json!(null),
        )
        .is_err()
    );
}
