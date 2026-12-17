//! Frame indexing and validated inclusive frame ranges.
//!
//! Telemetry sessions store samples in columnar vectors indexed by zero-based
//! frame number. [`FrameIndex`] prevents mixing frame positions with raw counts
//! or timestamps, and [`FrameRange`] guarantees that every evidence window has
//! `start <= end`.
//!
//! # Examples
//!
//! ```
//! use veda_core::{FrameIndex, FrameRange, ModelError};
//!
//! fn main() -> Result<(), ModelError> {
//!     let window = FrameRange::new(FrameIndex::new(12), FrameIndex::new(25))?;
//!     assert_eq!(window.len(), 14);
//!     assert!(window.contains(FrameIndex::new(18)));
//!     assert_eq!(window.to_string(), "F12-25");
//!     Ok(())
//! }
//! ```

use core::fmt;

use serde::{Deserialize, Serialize};

use crate::error::ModelError;

/// Zero-based index of a telemetry frame within a [`crate::Session`].
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct FrameIndex(usize);

impl FrameIndex {
    /// Creates a new zero-based frame index.
    #[must_use]
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    /// Returns the underlying zero-based index.
    #[must_use]
    pub const fn as_usize(self) -> usize {
        self.0
    }
}

impl From<usize> for FrameIndex {
    fn from(value: usize) -> Self {
        Self(value)
    }
}

impl fmt::Display for FrameIndex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "F{}", self.0)
    }
}

/// Validated inclusive range of telemetry frames where `start <= end`.
///
/// # Examples
///
/// ```
/// use veda_core::{FrameIndex, FrameRange, ModelError};
///
/// fn main() -> Result<(), ModelError> {
///     let range = FrameRange::new(FrameIndex::new(12), FrameIndex::new(25))?;
///     assert_eq!(range.len(), 14);
///     assert_eq!(range.to_string(), "F12-25");
///     Ok(())
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FrameRange {
    start: FrameIndex,
    end: FrameIndex,
}

impl FrameRange {
    /// Creates a validated inclusive frame range.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::InvalidFrameRange`] when `start > end`.
    pub const fn new(start: FrameIndex, end: FrameIndex) -> Result<Self, ModelError> {
        if start.0 > end.0 {
            return Err(ModelError::InvalidFrameRange {
                start: start.0,
                end: end.0,
            });
        }
        Ok(Self { start, end })
    }

    /// Returns the inclusive start frame index.
    #[must_use]
    pub const fn start(self) -> FrameIndex {
        self.start
    }

    /// Returns the inclusive end frame index.
    #[must_use]
    pub const fn end(self) -> FrameIndex {
        self.end
    }

    /// Returns the number of frames covered by this inclusive range.
    #[must_use]
    pub const fn len(self) -> usize {
        self.end.0 - self.start.0 + 1
    }

    /// Returns `false` because an inclusive range always covers at least one frame.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        false
    }

    /// Returns `true` when `frame` falls inside `[start, end]`.
    #[must_use]
    pub const fn contains(self, frame: FrameIndex) -> bool {
        frame.0 >= self.start.0 && frame.0 <= self.end.0
    }
}

impl fmt::Display for FrameRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.start == self.end {
            write!(f, "{}", self.start)
        } else {
            write!(f, "{}-{}", self.start, self.end.0)
        }
    }
}
