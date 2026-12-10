#![forbid(unsafe_code)]

//! Core domain model, parsers, exporters, deterministic analysis engine, and
//! agent report guardrails for **VEDA** (*Vehicle Evidence & Diagnostic Analyzer*).

/// Returns the crate version string.
#[must_use]
pub const fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::version;

    #[test]
    fn version_is_non_empty() {
        assert!(!version().is_empty());
    }
}
