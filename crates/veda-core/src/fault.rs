//! Protocol-agnostic diagnostic fault codes for OBD-II, OBD-I, and OEM tools.
//!
//! [`FaultCode`] validates fault identifiers at construction using byte
//! scanning without regular expressions according to its [`FaultSystem`]:
//!
//! - [`FaultSystem::Obd2`]: 5 ASCII characters starting with `P`, `C`, `B`, or
//!   `U` followed by 4 hexadecimal digits.
//! - [`FaultSystem::Obd1Blink`]: 1 to 4 ASCII digits for pre-OBD-II flash codes.
//! - [`FaultSystem::Manufacturer`]: non-empty printable ASCII OEM code.
//!
//! # Examples
//!
//! ```
//! use veda_core::{FaultCode, FaultStatus, FaultSystem, ModelError};
//!
//! fn main() -> Result<(), ModelError> {
//!     let dtc = FaultCode::new(FaultSystem::Obd2, "p0300", FaultStatus::Confirmed)?;
//!     assert_eq!(dtc.code(), "P0300");
//!     Ok(())
//! }
//! ```

use core::fmt;

use crate::error::ModelError;

/// Fault-code numbering system supported across OBD-II, OBD-I, and OEM protocols.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FaultSystem {
    /// Standard 5-character OBD-II diagnostic trouble code.
    ///
    /// Follows SAE J2012 and ISO 15031-6, such as `P0300`.
    #[default]
    Obd2,
    /// Pre-OBD-II blink or flash code such as `12` or `111`.
    Obd1Blink,
    /// Manufacturer-specific code outside standard OBD formats.
    Manufacturer,
}

impl fmt::Display for FaultSystem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Obd2 => f.write_str("OBD-II"),
            Self::Obd1Blink => f.write_str("OBD-I Blink"),
            Self::Manufacturer => f.write_str("Manufacturer"),
        }
    }
}

/// Lifecycle status of a recorded diagnostic fault code.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FaultStatus {
    /// Active confirmed Mode 03 fault.
    Confirmed,
    /// Pending fault detected during a current or recent drive cycle.
    Pending,
    /// Permanent Mode 0A fault retained until its monitor passes.
    Permanent,
    /// Stored or historic fault code.
    Historic,
    /// Status was not reported by the source tool.
    #[default]
    Unknown,
}

impl fmt::Display for FaultStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Confirmed => f.write_str("confirmed"),
            Self::Pending => f.write_str("pending"),
            Self::Permanent => f.write_str("permanent"),
            Self::Historic => f.write_str("historic"),
            Self::Unknown => f.write_str("unknown"),
        }
    }
}

/// Validated diagnostic fault code from any supported vehicle protocol.
///
/// # Examples
///
/// ```
/// use veda_core::{FaultCode, FaultStatus, FaultSystem, ModelError};
///
/// fn main() -> Result<(), ModelError> {
///     let blink = FaultCode::new(FaultSystem::Obd1Blink, "12", FaultStatus::Historic)?;
///     assert_eq!(blink.code(), "12");
///     Ok(())
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FaultCode {
    system: FaultSystem,
    code: Box<str>,
    status: FaultStatus,
    description: Option<Box<str>>,
    module: Option<Box<str>>,
}

impl FaultCode {
    /// Creates a validated fault code.
    ///
    /// For [`FaultSystem::Obd2`], the normalized code must be 5 ASCII characters:
    /// a prefix of `P`, `C`, `B`, or `U` followed by 4 hexadecimal digits.
    /// For [`FaultSystem::Obd1Blink`], the code must be 1 to 4 ASCII digits.
    /// For [`FaultSystem::Manufacturer`], the code must be non-empty printable ASCII.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::InvalidFaultCode`] if `raw_code` does not match the
    /// rules for `system`.
    pub fn new(
        system: FaultSystem,
        raw_code: &str,
        status: FaultStatus,
    ) -> Result<Self, ModelError> {
        let trimmed = raw_code.trim();
        let normalized = trimmed.to_ascii_uppercase();
        if !is_valid_fault_code(system, &normalized) {
            return Err(ModelError::InvalidFaultCode {
                code: trimmed.into(),
            });
        }
        Ok(Self {
            system,
            code: normalized.into_boxed_str(),
            status,
            description: None,
            module: None,
        })
    }

    /// Attaches an optional owning ECU module identifier such as `"PCM"`, `"BCMII"`, or `"RCM"`.
    #[must_use]
    pub fn with_module(mut self, module: &str) -> Self {
        let trimmed = module.trim();
        if !trimmed.is_empty() {
            self.module = Some(trimmed.to_ascii_uppercase().into_boxed_str());
        }
        self
    }

    /// Returns the optional owning ECU module code if recorded.
    #[must_use]
    pub fn module(&self) -> Option<&str> {
        self.module.as_deref()
    }

    /// Attaches an optional human-readable fault description.
    #[must_use]
    pub fn with_description(mut self, description: &str) -> Self {
        let trimmed = description.trim();
        if !trimmed.is_empty() {
            self.description = Some(trimmed.into());
        }
        self
    }

    /// Returns the fault numbering system.
    #[must_use]
    pub const fn system(&self) -> FaultSystem {
        self.system
    }

    /// Returns the normalized fault code string.
    #[must_use]
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Returns the lifecycle status of the fault.
    #[must_use]
    pub const fn status(&self) -> FaultStatus {
        self.status
    }

    /// Returns the optional fault description.
    #[must_use]
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }
}

impl fmt::Display for FaultCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({}, {})", self.code, self.system, self.status)
    }
}

fn is_valid_fault_code(system: FaultSystem, code: &str) -> bool {
    let bytes = code.as_bytes();
    match system {
        FaultSystem::Obd2 => {
            bytes.len() == 5
                && matches!(bytes[0], b'P' | b'C' | b'B' | b'U')
                && bytes[1..].iter().all(u8::is_ascii_hexdigit)
        }
        FaultSystem::Obd1Blink => {
            (1..=4).contains(&bytes.len()) && bytes.iter().all(u8::is_ascii_digit)
        }
        FaultSystem::Manufacturer => !bytes.is_empty() && bytes.iter().all(u8::is_ascii_graphic),
    }
}
