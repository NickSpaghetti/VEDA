//! Canonical physical units for telemetry channels and measurements.
//!
//! [`Unit`] normalizes common automotive units without regular expressions
//! so single-unit chart lanes, exporters, and deterministic analyzers share one
//! unambiguous unit representation. Unknown vendor labels are preserved verbatim
//! in [`Unit::Custom`].
//!
//! # Examples
//!
//! ```
//! use veda_core::Unit;
//!
//! assert_eq!(Unit::parse("kPa"), Unit::Kpa);
//! assert_eq!(Unit::parse("RPM"), Unit::Rpm);
//! assert_eq!(Unit::parse("λ"), Unit::Lambda);
//! assert_eq!(Unit::parse("psi"), Unit::Custom("psi".into()));
//! ```

use core::fmt;

/// Canonical physical unit for a telemetry channel or point measurement.
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash)]
pub enum Unit {
    /// Percentage (`%`).
    Percent,
    /// Kilopascals (`kPa`).
    Kpa,
    /// Pascals (`Pa`).
    Pa,
    /// Revolutions per minute (`rpm`).
    Rpm,
    /// Equivalence ratio (`lambda`).
    Lambda,
    /// Degrees Celsius (`degC`).
    Celsius,
    /// Kilometers per hour (`km/h`).
    Kph,
    /// Volts (`V`).
    Volts,
    /// Milliamperes (`mA`).
    Milliamps,
    /// Grams per second (`g/s`).
    GramsPerSecond,
    /// Degrees (`deg`).
    Degrees,
    /// Seconds (`s`).
    Seconds,
    /// Milliseconds (`ms`).
    Milliseconds,
    /// Millimeters (`mm`).
    Millimeters,
    /// Kilometers (`km`).
    Kilometers,
    /// Unitless ratio (`ratio`).
    Ratio,
    /// No physical unit (categorical states, counters, flags).
    #[default]
    Dimensionless,
    /// Preserved vendor or non-standard unit string.
    Custom(Box<str>),
}

impl Unit {
    /// Parses a raw unit label into a canonical [`Unit`].
    ///
    /// Matching uses direct string comparison with zero regular expressions.
    /// Unknown non-empty labels are preserved in [`Unit::Custom`].
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Self::Dimensionless;
        }
        match trimmed {
            "%" | "pct" | "percent" => Self::Percent,
            "kPa" | "kpa" | "KPA" => Self::Kpa,
            "Pa" | "pa" | "PA" => Self::Pa,
            "rpm" | "RPM" | "1/min" => Self::Rpm,
            "lambda" | "Lambda" | "λ" => Self::Lambda,
            "°C" | "degC" | "deg C" | "degree C" | "C" => Self::Celsius,
            "km/h" | "kph" | "KPH" => Self::Kph,
            "V" | "v" | "volts" => Self::Volts,
            "mA" | "ma" => Self::Milliamps,
            "g/s" | "g/sec" => Self::GramsPerSecond,
            "°" | "deg" | "degrees" => Self::Degrees,
            "s" | "sec" => Self::Seconds,
            "ms" | "msec" => Self::Milliseconds,
            "mm" => Self::Millimeters,
            "km" => Self::Kilometers,
            "ratio" => Self::Ratio,
            other => Self::Custom(other.into()),
        }
    }

    /// Returns the canonical short unit symbol.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Percent => "%",
            Self::Kpa => "kPa",
            Self::Pa => "Pa",
            Self::Rpm => "rpm",
            Self::Lambda => "lambda",
            Self::Celsius => "degC",
            Self::Kph => "km/h",
            Self::Volts => "V",
            Self::Milliamps => "mA",
            Self::GramsPerSecond => "g/s",
            Self::Degrees => "deg",
            Self::Seconds => "s",
            Self::Milliseconds => "ms",
            Self::Millimeters => "mm",
            Self::Kilometers => "km",
            Self::Ratio => "ratio",
            Self::Dimensionless => "",
            Self::Custom(s) => s,
        }
    }
}

impl fmt::Display for Unit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
