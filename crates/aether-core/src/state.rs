//! The explicit playback state machine.
//!
//! The engine owns the authoritative state and drives it only through
//! [`PlaybackState::apply`], which rejects transitions that make no sense
//! (e.g. `Pause` while `Idle`). The UI mirrors the state from events.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum PlaybackState {
    /// Nothing loaded.
    #[default]
    Idle,
    /// Probing / opening the media.
    Opening,
    Playing,
    Paused,
    /// Reached the end of the media (still loaded; can seek or replay).
    Ended,
    /// Unloaded by the user.
    Stopped,
    /// Opening or playback failed; details are reported by an event.
    Error,
}

/// Inputs to the state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateInput {
    Open,
    /// Media opened successfully.
    Opened {
        autoplay: bool,
    },
    Play,
    Pause,
    EndReached,
    /// Seeking from `Ended` returns to `Paused`.
    Seeked,
    Stop,
    Fail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidTransition {
    pub from: PlaybackState,
    pub input: StateInput,
}

impl fmt::Display for InvalidTransition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "invalid transition {:?} --{:?}-->",
            self.from, self.input
        )
    }
}
impl std::error::Error for InvalidTransition {}

impl PlaybackState {
    /// Media is loaded (seekable / has tracks).
    pub fn is_loaded(self) -> bool {
        matches!(self, Self::Playing | Self::Paused | Self::Ended)
    }

    pub fn is_playing(self) -> bool {
        self == Self::Playing
    }

    /// Computes the next state, or rejects the input.
    pub fn next(self, input: StateInput) -> Result<Self, InvalidTransition> {
        use PlaybackState::*;
        use StateInput as I;
        let next = match (self, input) {
            (_, I::Open) => Opening,
            (_, I::Fail) => Error,
            (Opening, I::Opened { autoplay }) => {
                if autoplay {
                    Playing
                } else {
                    Paused
                }
            }
            (Playing | Paused | Ended, I::Play) => Playing,
            (Playing | Paused, I::Pause) => Paused,
            (Playing | Paused, I::EndReached) => Ended,
            (Ended, I::Seeked) => Paused,
            (Playing | Paused, I::Seeked) => self,
            (Opening | Playing | Paused | Ended, I::Stop) => Stopped,
            (Idle | Stopped | Error, I::Stop) => self,
            (from, input) => return Err(InvalidTransition { from, input }),
        };
        Ok(next)
    }

    /// Applies an input in place; returns whether the state changed.
    pub fn apply(&mut self, input: StateInput) -> Result<bool, InvalidTransition> {
        let n = self.next(input)?;
        let changed = n != *self;
        *self = n;
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::PlaybackState::*;
    use super::*;

    #[test]
    fn happy_path() {
        let mut s = Idle;
        assert!(s.apply(StateInput::Open).unwrap());
        assert_eq!(s, Opening);
        s.apply(StateInput::Opened { autoplay: true }).unwrap();
        assert_eq!(s, Playing);
        s.apply(StateInput::Pause).unwrap();
        assert_eq!(s, Paused);
        s.apply(StateInput::Play).unwrap();
        s.apply(StateInput::EndReached).unwrap();
        assert_eq!(s, Ended);
        s.apply(StateInput::Seeked).unwrap();
        assert_eq!(s, Paused);
        s.apply(StateInput::Stop).unwrap();
        assert_eq!(s, Stopped);
    }

    #[test]
    fn opened_without_autoplay_pauses() {
        assert_eq!(
            Opening
                .next(StateInput::Opened { autoplay: false })
                .unwrap(),
            Paused
        );
    }

    #[test]
    fn invalid_transitions_are_rejected() {
        assert!(Idle.next(StateInput::Pause).is_err());
        assert!(Idle.next(StateInput::Play).is_err());
        assert!(Stopped.next(StateInput::EndReached).is_err());
        assert!(Playing.next(StateInput::Opened { autoplay: true }).is_err());
        assert!(Opening.next(StateInput::Pause).is_err());
    }

    #[test]
    fn open_and_fail_are_always_allowed() {
        for s in [Idle, Opening, Playing, Paused, Ended, Stopped, Error] {
            assert_eq!(s.next(StateInput::Open).unwrap(), Opening);
            assert_eq!(s.next(StateInput::Fail).unwrap(), Error);
        }
    }

    #[test]
    fn stop_is_idempotent() {
        let mut s = Stopped;
        assert!(!s.apply(StateInput::Stop).unwrap());
    }
}
