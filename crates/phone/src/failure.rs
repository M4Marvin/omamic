//! What went wrong, as data. The app chooses and translates the words.

use omamic_state::types::{Code as StateCode, Failure as StateFailure, Stream};
use omamic_state::wire::PairFinalOutcome;
use std::error::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum PairOutcome {
    Busy,
    Full,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Code {
    Busy,
    Unauthorized,
    Unsupported,
    Invalid,
    RevisionConflict,
    RouteConflict,
}

impl From<StateCode> for Code {
    fn from(code: StateCode) -> Self {
        match code {
            StateCode::Busy => Code::Busy,
            StateCode::Unauthorized => Code::Unauthorized,
            StateCode::Unsupported => Code::Unsupported,
            StateCode::Invalid => Code::Invalid,
            StateCode::RevisionConflict => Code::RevisionConflict,
            StateCode::RouteConflict => Code::RouteConflict,
        }
    }
}

#[derive(Clone, Debug, PartialEq, uniffi::Error)]
pub enum Failure {
    Cancelled,
    ConnectTimeout,
    ControlTimeout,
    IdentityChanged,
    ProtocolMismatch,
    Revoked,
    Moved,
    InUse {
        owner: Option<String>,
        generation: u64,
    },
    ComputerRefused {
        reason: Code,
    },
    UnexpectedReply,
    NoDesktopSelected,
    AudioUnavailable,
    AudioFault {
        stream: String,
    },
    PairingRejected,
    PairingTimedOut,
    PairingFailed {
        outcome: PairOutcome,
    },
    DesktopUnavailable,
    DesktopStorageFailed,
    LocalStorageFailed,
    EpochExhausted,
    EngineClosed,
    EngineBusy,
    Internal {
        detail: String,
    },
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Internal { detail } => f.write_str(detail),
            other => write!(f, "{other:?}"),
        }
    }
}

impl Error for Failure {}

impl From<StateFailure> for Failure {
    fn from(failure: StateFailure) -> Self {
        match failure {
            StateFailure::InUse { owner, generation } => Failure::InUse {
                owner: owner.map(|name| name.as_str().to_string()),
                generation: generation.0,
            },
            StateFailure::Revoked => Failure::Revoked,
            StateFailure::ConnectTimeout => Failure::ConnectTimeout,
            StateFailure::ControlTimeout => Failure::ControlTimeout,
            StateFailure::IdentityChanged => Failure::IdentityChanged,
            StateFailure::ProtocolMismatch => Failure::ProtocolMismatch,
            StateFailure::ComputerRefused { code } => Failure::ComputerRefused {
                reason: code.into(),
            },
            StateFailure::UnexpectedReply => Failure::UnexpectedReply,
            StateFailure::Cancelled => Failure::Cancelled,
            StateFailure::NoDesktopSelected => Failure::NoDesktopSelected,
            StateFailure::AudioUnavailable => Failure::AudioUnavailable,
            StateFailure::PairingRejected => Failure::PairingRejected,
            StateFailure::PairingTimedOut => Failure::PairingTimedOut,
            StateFailure::DesktopUnavailable => Failure::DesktopUnavailable,
            StateFailure::PairingFailed { outcome } => match outcome {
                PairFinalOutcome::Declined => Failure::PairingRejected,
                PairFinalOutcome::Expired => Failure::PairingTimedOut,
                PairFinalOutcome::Busy => Failure::PairingFailed {
                    outcome: PairOutcome::Busy,
                },
                PairFinalOutcome::Full => Failure::PairingFailed {
                    outcome: PairOutcome::Full,
                },
                PairFinalOutcome::Cancelled | PairFinalOutcome::Committed => {
                    Failure::PairingFailed {
                        outcome: PairOutcome::Cancelled,
                    }
                }
            },
            StateFailure::AudioFault { stream } => Failure::AudioFault {
                stream: match stream {
                    Stream::Mic => "mic".to_string(),
                    Stream::Playback => "playback".to_string(),
                },
            },
            StateFailure::DesktopStorageFailed => Failure::DesktopStorageFailed,
            StateFailure::LocalStorageFailed => Failure::LocalStorageFailed,
            StateFailure::EpochExhausted => Failure::EpochExhausted,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omamic_state::types::{Code as StateCode, DisplayName, Generation};

    #[test]
    fn every_state_failure_variant_maps_exhaustively() {
        let owner = DisplayName::new("Phone").unwrap();
        let cases = vec![
            StateFailure::InUse {
                owner: Some(owner),
                generation: Generation(7),
            },
            StateFailure::Revoked,
            StateFailure::ConnectTimeout,
            StateFailure::ControlTimeout,
            StateFailure::IdentityChanged,
            StateFailure::ProtocolMismatch,
            StateFailure::ComputerRefused {
                code: StateCode::RouteConflict,
            },
            StateFailure::UnexpectedReply,
            StateFailure::Cancelled,
            StateFailure::NoDesktopSelected,
            StateFailure::AudioUnavailable,
            StateFailure::PairingRejected,
            StateFailure::PairingTimedOut,
            StateFailure::DesktopUnavailable,
            StateFailure::PairingFailed {
                outcome: PairFinalOutcome::Declined,
            },
            StateFailure::PairingFailed {
                outcome: PairFinalOutcome::Expired,
            },
            StateFailure::PairingFailed {
                outcome: PairFinalOutcome::Busy,
            },
            StateFailure::PairingFailed {
                outcome: PairFinalOutcome::Full,
            },
            StateFailure::PairingFailed {
                outcome: PairFinalOutcome::Cancelled,
            },
            StateFailure::AudioFault {
                stream: Stream::Playback,
            },
            StateFailure::DesktopStorageFailed,
            StateFailure::LocalStorageFailed,
            StateFailure::EpochExhausted,
        ];
        for failure in cases {
            let expected = match &failure {
                StateFailure::InUse { owner, generation } => Failure::InUse {
                    owner: owner.as_ref().map(|name| name.as_str().to_string()),
                    generation: generation.0,
                },
                StateFailure::Revoked => Failure::Revoked,
                StateFailure::ConnectTimeout => Failure::ConnectTimeout,
                StateFailure::ControlTimeout => Failure::ControlTimeout,
                StateFailure::IdentityChanged => Failure::IdentityChanged,
                StateFailure::ProtocolMismatch => Failure::ProtocolMismatch,
                StateFailure::ComputerRefused { code } => Failure::ComputerRefused {
                    reason: (*code).into(),
                },
                StateFailure::UnexpectedReply => Failure::UnexpectedReply,
                StateFailure::Cancelled => Failure::Cancelled,
                StateFailure::NoDesktopSelected => Failure::NoDesktopSelected,
                StateFailure::AudioUnavailable => Failure::AudioUnavailable,
                StateFailure::PairingRejected => Failure::PairingRejected,
                StateFailure::PairingTimedOut => Failure::PairingTimedOut,
                StateFailure::DesktopUnavailable => Failure::DesktopUnavailable,
                StateFailure::PairingFailed { outcome } => match outcome {
                    PairFinalOutcome::Declined => Failure::PairingRejected,
                    PairFinalOutcome::Expired => Failure::PairingTimedOut,
                    PairFinalOutcome::Busy => Failure::PairingFailed {
                        outcome: PairOutcome::Busy,
                    },
                    PairFinalOutcome::Full => Failure::PairingFailed {
                        outcome: PairOutcome::Full,
                    },
                    PairFinalOutcome::Cancelled | PairFinalOutcome::Committed => {
                        Failure::PairingFailed {
                            outcome: PairOutcome::Cancelled,
                        }
                    }
                },
                StateFailure::AudioFault { stream } => Failure::AudioFault {
                    stream: match stream {
                        Stream::Mic => "mic".to_string(),
                        Stream::Playback => "playback".to_string(),
                    },
                },
                StateFailure::DesktopStorageFailed => Failure::DesktopStorageFailed,
                StateFailure::LocalStorageFailed => Failure::LocalStorageFailed,
                StateFailure::EpochExhausted => Failure::EpochExhausted,
            };
            assert_eq!(Failure::from(failure), expected);
        }
    }

    #[test]
    fn state_failures_map_cleanly() {
        assert_eq!(Failure::from(StateFailure::Revoked), Failure::Revoked);
        assert_eq!(
            Failure::from(StateFailure::InUse {
                owner: None,
                generation: Generation(7),
            }),
            Failure::InUse {
                owner: None,
                generation: 7,
            }
        );
        assert_eq!(
            Failure::from(StateFailure::ComputerRefused {
                code: StateCode::RouteConflict,
            }),
            Failure::ComputerRefused {
                reason: Code::RouteConflict,
            }
        );
        assert_eq!(
            Failure::from(StateFailure::AudioFault {
                stream: Stream::Mic,
            }),
            Failure::AudioFault {
                stream: "mic".to_string(),
            }
        );
    }
}
