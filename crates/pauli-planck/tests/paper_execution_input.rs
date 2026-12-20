#[path = "../examples/paper_execution_support/input.rs"]
mod input;

use std::path::Path;

use input::{LabInput, Mode};

fn parse(
    mode: &str,
    endpoint: &str,
    directory: &str,
    tokens: &str,
) -> std::io::Result<LabInput> {
    LabInput::parse(
        [mode, endpoint, directory].map(str::to_owned),
        tokens,
    )
}

#[test]
fn execution_and_recovery_modes_are_explicit() {
    let execute = parse(
        "execute",
        "127.0.0.1:9000",
        "/tmp/fictional-run/pauli-state",
        "7 8",
    )
    .unwrap();

    assert_eq!(execute.mode, Mode::Execute);
    assert_eq!(execute.tokens, [7, 8]);

    assert_eq!(
        execute.state_dir,
        Path::new("/tmp/fictional-run/pauli-state"),
    );

    assert_eq!(execute.endpoint.port(), 9000);

    let recover = parse(
        "recover",
        "127.0.0.1:9000",
        "/tmp/fictional-run/pauli-state",
        "7 8",
    )
    .unwrap();

    assert_eq!(recover.mode, Mode::Recover);

    assert!(
        parse(
            "live",
            "127.0.0.1:9000",
            "/tmp/fictional-run/pauli-state",
            "7 8",
        )
        .is_err()
    );
}

#[test]
fn non_loopback_destinations_are_rejected() {
    for endpoint in [
        "192.0.2.10:9000",
        "0.0.0.0:9000",
        "127.0.0.1:0",
        "127.0.0.2:9000",
        "[::1]:9000",
        "localhost:9000",
    ] {
        assert!(
            parse(
                "execute",
                endpoint,
                "/tmp/fictional-run/pauli-state",
                "7 8",
            )
            .is_err(),
            "{endpoint}",
        );
    }
}

#[test]
fn state_directory_must_be_explicit() {
    for directory in [
        "",
        "pauli-state",
        "/tmp",
        "/tmp/fictional-run/../pauli-state",
        "/tmp/fictional-run/other-state",
    ] {
        assert!(
            parse(
                "execute",
                "127.0.0.1:9000",
                directory,
                "7 8",
            )
            .is_err(),
            "{directory}",
        );
    }
}

#[test]
fn credentials_are_strictly_separated() {
    for tokens in [
        "",
        "7",
        "7 7",
        "0 8",
        "7 0",
        "7 8 9",
        "abc 8",
        "7 -8",
    ] {
        assert!(
            parse(
                "execute",
                "127.0.0.1:9000",
                "/tmp/fictional-run/pauli-state",
                tokens,
            )
            .is_err(),
        );
    }
}

#[test]
fn oversized_input_and_extra_arguments_are_rejected() {
    assert!(
        parse(
            "execute",
            "127.0.0.1:9000",
            "/tmp/fictional-run/pauli-state",
            &" ".repeat(129),
        )
        .is_err()
    );

    assert!(
        LabInput::parse(
            [
                "execute",
                "127.0.0.1:9000",
                "/tmp/fictional-run/pauli-state",
                "unexpected",
            ]
            .map(str::to_owned),
            "7 8",
        )
        .is_err()
    );
}
