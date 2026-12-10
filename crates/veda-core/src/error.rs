//! Typed domain errors for the VEDA session model.
//!
//! Every fallible constructor or mutator in `veda-core` returns [`ModelError`]
//! instead of panicking on untrusted input. Callers can match on variants to
//! surface structured validation diagnostics to CLI, TUI, MCP, or web users.

use core::fmt;

/// Errors returned when constructing or mutating core VEDA domain types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    /// A channel identifier was empty or contained only whitespace.
    EmptyChannelId,
    /// A channel identifier contained non-ASCII or control characters.
    InvalidChannelId {
        /// The rejected identifier.
        value: Box<str>,
    },
    /// A frame range had `start > end`.
    InvalidFrameRange {
        /// Inclusive start frame index.
        start: usize,
        /// Inclusive end frame index.
        end: usize,
    },
    /// A fault code string did not satisfy the rules for its fault system.
    InvalidFaultCode {
        /// The rejected fault code string.
        code: Box<str>,
    },
    /// A categorical value was empty or contained only whitespace.
    EmptyCategoryValue,
    /// A categorical dictionary exceeded `u16::MAX` distinct values.
    CategoryDictionaryFull,
    /// A point measurement label was empty or contained only whitespace.
    EmptyMeasurementLabel,
    /// A channel's sample count did not match the session's frame count.
    FrameCountMismatch {
        /// Channel identifier that failed validation.
        channel: Box<str>,
        /// Expected frame count from the session.
        expected: usize,
        /// Actual sample count in the channel.
        actual: usize,
    },
    /// A channel with the same identifier already exists in the session.
    DuplicateChannel {
        /// The duplicate channel identifier.
        channel: Box<str>,
    },
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyChannelId => write!(f, "channel identifier must not be empty"),
            Self::InvalidChannelId { value } => {
                write!(f, "invalid channel identifier: {value:?}")
            }
            Self::InvalidFrameRange { start, end } => {
                write!(f, "invalid frame range: start F{start} exceeds end F{end}")
            }
            Self::InvalidFaultCode { code } => {
                write!(f, "invalid fault code: {code:?}")
            }
            Self::EmptyCategoryValue => write!(f, "categorical value must not be empty"),
            Self::CategoryDictionaryFull => {
                write!(f, "categorical dictionary exceeded 65535 distinct values")
            }
            Self::EmptyMeasurementLabel => {
                write!(f, "point measurement label must not be empty")
            }
            Self::FrameCountMismatch {
                channel,
                expected,
                actual,
            } => {
                write!(
                    f,
                    "channel {channel:?} has {actual} samples, expected {expected}"
                )
            }
            Self::DuplicateChannel { channel } => {
                write!(f, "duplicate channel identifier: {channel:?}")
            }
        }
    }
}

impl std::error::Error for ModelError {}
