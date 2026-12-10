//! Columnar channel storage for numeric and categorical signals.
//!
//! Channels use a `Struct-of-Arrays` layout instead of per-frame maps so large
//! drives stay contiguous in memory and fast to scan or downsample:
//!
//! - [`ChannelId`] guarantees non-empty printable ASCII channel identifiers.
//! - [`ChannelValues::Numeric`] stores `Vec<Option<f32>>`, preserving `None`
//!   null gaps for uninitialized or dropped samples.
//! - [`ChannelValues::Categorical`] stores a [`CategoricalColumn`] that interns
//!   each distinct string label once and keeps one `Option<u16>` index per frame.

use core::fmt;

use crate::error::ModelError;
use crate::frame::FrameIndex;
use crate::unit::Unit;

/// Canonical, non-empty ASCII identifier for a telemetry channel.
///
/// # Examples
///
/// ```
/// use veda_core::{ChannelId, ModelError};
///
/// fn main() -> Result<(), ModelError> {
///     let id = ChannelId::new("  intake_map  ")?;
///     assert_eq!(id.as_str(), "intake_map");
///     Ok(())
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChannelId(Box<str>);

impl ChannelId {
    /// Creates a validated channel identifier.
    ///
    /// Leading and trailing whitespace is trimmed. Identifiers must be non-empty
    /// printable ASCII without control characters.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::EmptyChannelId`] if the trimmed string is empty, or
    /// [`ModelError::InvalidChannelId`] if it contains non-ASCII or control characters.
    pub fn new(raw: &str) -> Result<Self, ModelError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(ModelError::EmptyChannelId);
        }
        if !trimmed.bytes().all(|b| b.is_ascii_graphic() || b == b' ') {
            return Err(ModelError::InvalidChannelId {
                value: trimmed.into(),
            });
        }
        Ok(Self(trimmed.into()))
    }

    /// Returns the identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ChannelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Dictionary-interned categorical telemetry column.
///
/// Stores each unique string label once in `dictionary` and one `Option<u16>`
/// index per frame so high-frequency state channels stay compact in RAM.
///
/// # Examples
///
/// ```
/// use veda_core::{CategoricalColumn, FrameIndex, ModelError};
///
/// fn main() -> Result<(), ModelError> {
///     let mut col = CategoricalColumn::with_capacity(3);
///     col.push(None)?;
///     col.push(Some("OL"))?;
///     col.push(Some("CL"))?;
///
///     assert_eq!(col.dictionary().len(), 2);
///     assert_eq!(col.get(FrameIndex::new(2)), Some("CL"));
///     Ok(())
/// }
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CategoricalColumn {
    dictionary: Vec<Box<str>>,
    indices: Vec<Option<u16>>,
}

impl CategoricalColumn {
    /// Creates an empty categorical column.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            dictionary: Vec::new(),
            indices: Vec::new(),
        }
    }

    /// Creates an empty categorical column pre-allocated for `frame_capacity` frames.
    #[must_use]
    pub fn with_capacity(frame_capacity: usize) -> Self {
        Self {
            dictionary: Vec::new(),
            indices: Vec::with_capacity(frame_capacity),
        }
    }

    /// Interns `value` in the dictionary and returns its `u16` index.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::EmptyCategoryValue`] if `value` is empty after trimming,
    /// or [`ModelError::CategoryDictionaryFull`] if the dictionary already holds
    /// `u16::MAX` distinct values.
    pub fn intern(&mut self, value: &str) -> Result<u16, ModelError> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(ModelError::EmptyCategoryValue);
        }
        if let Some(pos) = self.dictionary.iter().position(|s| s.as_ref() == trimmed) {
            return u16::try_from(pos).map_err(|_| ModelError::CategoryDictionaryFull);
        }
        let next_idx =
            u16::try_from(self.dictionary.len()).map_err(|_| ModelError::CategoryDictionaryFull)?;
        self.dictionary.push(trimmed.into());
        Ok(next_idx)
    }

    /// Appends one frame sample (`Some(label)` or `None` for missing).
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::EmptyCategoryValue`] or [`ModelError::CategoryDictionaryFull`]
    /// if `value` is `Some(...)` and cannot be interned.
    pub fn push(&mut self, value: Option<&str>) -> Result<(), ModelError> {
        let idx = match value {
            Some(v) => Some(self.intern(v)?),
            None => None,
        };
        self.indices.push(idx);
        Ok(())
    }

    /// Returns the categorical label at `frame`, if present.
    #[must_use]
    pub fn get(&self, frame: FrameIndex) -> Option<&str> {
        let idx = (*self.indices.get(frame.as_usize())?)?;
        self.dictionary.get(usize::from(idx)).map(AsRef::as_ref)
    }

    /// Returns the number of frames stored in this column.
    #[must_use]
    pub fn len(&self) -> usize {
        self.indices.len()
    }

    /// Returns `true` when this column holds zero frames.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    /// Returns the distinct interned labels in dictionary order.
    #[must_use]
    pub fn dictionary(&self) -> &[Box<str>] {
        &self.dictionary
    }

    /// Returns the raw per-frame dictionary indices.
    #[must_use]
    pub fn indices(&self) -> &[Option<u16>] {
        &self.indices
    }
}

/// Columnar sample storage for a single telemetry channel.
#[derive(Debug, Clone, PartialEq)]
pub enum ChannelValues {
    /// Contiguous floating-point samples with `None` for missing frames.
    Numeric(Vec<Option<f32>>),
    /// Dictionary-interned categorical samples with `None` for missing frames.
    Categorical(CategoricalColumn),
}

impl ChannelValues {
    /// Returns the number of frame slots in this column.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Numeric(v) => v.len(),
            Self::Categorical(c) => c.len(),
        }
    }

    /// Returns `true` when this column holds zero frames.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns the numeric slice when this column is [`Self::Numeric`].
    #[must_use]
    pub fn as_numeric(&self) -> Option<&[Option<f32>]> {
        match self {
            Self::Numeric(v) => Some(v),
            Self::Categorical(_) => None,
        }
    }

    /// Returns the categorical column when this column is [`Self::Categorical`].
    #[must_use]
    pub fn as_categorical(&self) -> Option<&CategoricalColumn> {
        match self {
            Self::Numeric(_) => None,
            Self::Categorical(c) => Some(c),
        }
    }
}

/// A single telemetry channel with canonical identity, unit, and columnar data.
#[derive(Debug, Clone, PartialEq)]
pub struct Channel {
    id: ChannelId,
    label: Box<str>,
    unit: Unit,
    values: ChannelValues,
}

impl Channel {
    /// Creates a new telemetry channel.
    ///
    /// If `label` is empty after trimming, `id` is used as the display label.
    #[must_use]
    pub fn new(id: ChannelId, label: &str, unit: Unit, values: ChannelValues) -> Self {
        let trimmed = label.trim();
        let display_label: Box<str> = if trimmed.is_empty() {
            id.as_str().into()
        } else {
            trimmed.into()
        };
        Self {
            id,
            label: display_label,
            unit,
            values,
        }
    }

    /// Creates a numeric `Vec<Option<f32>>` channel.
    #[must_use]
    pub fn numeric(id: ChannelId, label: &str, unit: Unit, values: Vec<Option<f32>>) -> Self {
        Self::new(id, label, unit, ChannelValues::Numeric(values))
    }

    /// Creates a dictionary-interned categorical channel.
    #[must_use]
    pub fn categorical(id: ChannelId, label: &str, values: CategoricalColumn) -> Self {
        Self::new(
            id,
            label,
            Unit::Dimensionless,
            ChannelValues::Categorical(values),
        )
    }

    /// Returns the canonical channel identifier.
    #[must_use]
    pub const fn id(&self) -> &ChannelId {
        &self.id
    }

    /// Returns the human-readable channel label.
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Returns the canonical physical unit.
    #[must_use]
    pub const fn unit(&self) -> &Unit {
        &self.unit
    }

    /// Returns the columnar values stored for this channel.
    #[must_use]
    pub const fn values(&self) -> &ChannelValues {
        &self.values
    }

    /// Returns the number of frames in this channel.
    #[must_use]
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// Returns `true` when this channel holds zero frames.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Returns the numeric sample at `frame`, if present.
    ///
    /// Returns `None` when the channel is categorical, the sample is missing,
    /// or `frame` is out of bounds.
    #[must_use]
    pub fn numeric_at(&self, frame: FrameIndex) -> Option<f32> {
        let slice = self.values.as_numeric()?;
        *slice.get(frame.as_usize())?
    }

    /// Returns the categorical label at `frame`, if present.
    ///
    /// Returns `None` when the channel is numeric, the sample is missing, or
    /// `frame` is out of bounds.
    #[must_use]
    pub fn category_at(&self, frame: FrameIndex) -> Option<&str> {
        self.values.as_categorical()?.get(frame)
    }
}
