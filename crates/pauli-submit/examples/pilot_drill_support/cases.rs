use Case::*;
use pauli_submit::inspection::AttemptState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    Claim,
    Marker,
    LostReply,
    Timeout,
    Decline,
    Accepted,
    Cancel,
    Checkpoint,
    Complete,
}

pub const CASES: [Case; 9] = [
    Claim, Marker, LostReply, Timeout, Decline, Accepted, Cancel, Checkpoint, Complete,
];

impl Case {
    pub fn name(self) -> &'static str {
        match self {
            Claim => "claim",
            Marker => "marker",
            LostReply => "lost-reply",
            Timeout => "timeout",
            Decline => "decline",
            Accepted => "accepted",
            Cancel => "cancel",
            Checkpoint => "checkpoint",
            Complete => "complete",
        }
    }

    pub fn exit_code(self) -> i32 {
        match self {
            Timeout | Decline | Complete => 0,
            _ => super::INTERRUPTED,
        }
    }

    pub fn stop(self, point: Case) {
        if self == point {
            std::process::exit(super::INTERRUPTED);
        }
    }

    pub fn state(self) -> AttemptState {
        match self {
            Claim => AttemptState::ClaimOnly,
            Marker | LostReply => AttemptState::SendStartedOutcomeMissing,
            Timeout => AttemptState::UncertainRecorded,
            Decline => AttemptState::DeclineRecorded,
            _ => AttemptState::AcceptedRecorded,
        }
    }

    pub fn cancelled(self) -> bool {
        matches!(self, Cancel | Checkpoint | Complete)
    }
}
