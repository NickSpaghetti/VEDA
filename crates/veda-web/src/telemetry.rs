//! Optional OpenTelemetry OTLP exporter wiring for `veda-web`.
//!
//! When `OTEL_EXPORTER_OTLP_ENDPOINT` is present in the environment (for example
//! pointing at the standalone Aspire Dashboard started via `make aspire-up`),
//! [`init_from_env`] installs a `tracing` subscriber backed by
//! `opentelemetry-otlp` over HTTP/protobuf and returns a [`TelemetryGuard`]
//! that flushes pending spans on drop. When the variable is unset, startup
//! incurs zero exporter overhead.

use std::env;

use opentelemetry::trace::TracerProvider as _;
use opentelemetry_otlp::WithExportConfig;
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::trace::SdkTracerProvider;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// Holds the active OpenTelemetry tracer provider and flushes it on drop.
#[derive(Debug)]
pub struct TelemetryGuard {
    provider: Option<SdkTracerProvider>,
}

impl TelemetryGuard {
    /// Returns `true` when OTLP export was enabled via `OTEL_EXPORTER_OTLP_ENDPOINT`.
    #[must_use]
    pub const fn is_otlp_enabled(&self) -> bool {
        self.provider.is_some()
    }
}

impl Drop for TelemetryGuard {
    fn drop(&mut self) {
        if let Some(provider) = self.provider.take() {
            let _ = provider.shutdown();
        }
    }
}

/// Initializes optional OTLP tracing if `OTEL_EXPORTER_OTLP_ENDPOINT` is set.
///
/// Failures to reach or configure the OTLP endpoint are logged to stderr
/// without preventing `veda-web` from booting.
#[must_use]
pub fn init_from_env() -> TelemetryGuard {
    use crate::routes::env_keys;
    let endpoint = env::var(env_keys::OTEL_EXPORTER_OTLP_ENDPOINT)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    let Some(endpoint) = endpoint else {
        return TelemetryGuard { provider: None };
    };

    let service_name = env::var(env_keys::OTEL_SERVICE_NAME)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "veda-web".to_owned());

    let exporter = match opentelemetry_otlp::SpanExporter::builder()
        .with_http()
        .with_endpoint(endpoint)
        .build()
    {
        Ok(exp) => exp,
        Err(err) => {
            eprintln!("veda-web: failed to initialize OTLP exporter: {err}");
            return TelemetryGuard { provider: None };
        }
    };

    let provider = SdkTracerProvider::builder()
        .with_resource(Resource::builder().with_service_name(service_name).build())
        .with_simple_exporter(exporter)
        .build();

    let tracer = provider.tracer("veda-web");
    let otel_layer = tracing_opentelemetry::layer().with_tracer(tracer);
    let _ = tracing_subscriber::registry().with(otel_layer).try_init();

    TelemetryGuard {
        provider: Some(provider),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_when_otlp_endpoint_unset() {
        if env::var_os(crate::routes::env_keys::OTEL_EXPORTER_OTLP_ENDPOINT).is_none() {
            let guard = init_from_env();
            assert!(!guard.is_otlp_enabled());
        }
    }
}
