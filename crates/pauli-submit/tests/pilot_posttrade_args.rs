//! Verify that the diagnostic interface cannot
//! select a submission or cancellation command.

#[path = "../examples/pilot_posttrade_support/args.rs"]
mod args;

use args::{Action, parse};

use std::path::PathBuf;

fn strings(values: &[&str]) -> Vec<String> {
    values
        .iter()
        .map(|v| (*v).to_owned())
        .collect()
}

#[test]
fn accepts_only_explicit_diagnostic_actions() {
    let cases = [
        (
            vec!["inspect", "a", "l"],
            Action::Inspect,
        ),
        (
            vec!["verify", "a", "l"],
            Action::Verify,
        ),
        (
            vec!["observe", "a", "l", "e"],
            Action::Observe {
                env: "e".into(),
            },
        ),
        (
            vec!["audit", "a", "l", "f"],
            Action::Audit {
                evidence: "f".into(),
            },
        ),
        (
            vec!["capture", "a", "l", "e", "f"],
            Action::Capture {
                env: "e".into(),
                output: "f".into(),
            },
        ),
    ];

    for (input, expected) in cases {
        let command = parse(
            &strings(&input),
        )
        .unwrap();

        assert_eq!(
            command.action,
            expected,
        );

        assert_eq!(
            command.attempt,
            PathBuf::from("a"),
        );

        assert_eq!(
            command.locks,
            PathBuf::from("l"),
        );
    }
}

#[test]
fn rejects_mutating_commands_and_ambiguous_arguments() {
    for input in [
        vec![],
        vec!["submit", "a", "l"],
        vec!["cancel", "a", "l"],
        vec!["publish", "a", "l", "e"],
        vec!["record", "a", "l"],
        vec!["observe", "a", "l"],
        vec!["audit", "a", "l", " "],
        vec!["inspect", "a", "l", "extra"],
    ] {
        assert!(
            parse(
                &strings(&input),
            )
            .is_err()
        );
    }
}
