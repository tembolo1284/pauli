//! Explicit, single-operation post-trade commands.

use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Inspect,

    Observe {
        env: PathBuf,
    },

    Capture {
        env: PathBuf,
        output: PathBuf,
    },

    Audit {
        evidence: PathBuf,
    },

    Verify,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Command {
    pub attempt: PathBuf,
    pub locks: PathBuf,
    pub action: Action,
}

pub fn parse(
    args: &[String],
) -> Result<Command, &'static str> {
    let [verb, attempt, locks, rest @ ..] = args else {
        return Err(
            "expected ACTION ATTEMPT_FILE LOCK_DIR [arguments]",
        );
    };

    if args.iter().any(|arg| arg.trim().is_empty()) {
        return Err("empty argument");
    }

    let action = match (verb.as_str(), rest) {
        ("inspect", []) => Action::Inspect,

        ("observe", [env]) => Action::Observe {
            env: env.into(),
        },

        ("capture", [env, output]) => Action::Capture {
            env: env.into(),
            output: output.into(),
        },

        ("audit", [evidence]) => Action::Audit {
            evidence: evidence.into(),
        },

        ("verify", []) => Action::Verify,

        _ => {
            return Err(
                "invalid post-trade action or argument count",
            );
        }
    };

    Ok(Command {
        attempt: attempt.into(),
        locks: locks.into(),
        action,
    })
}
