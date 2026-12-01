//! Optional host-owned phase collection. Neither engine crate installs a subscriber.
pub use flow_publication::document::telemetry::{phase_event, phase_span};

#[cfg(all(feature = "telemetry", not(target_arch = "wasm32")))]
pub fn init() -> anyhow::Result<()> {
    use tracing_subscriber::{
        EnvFilter,
        fmt::{format::FmtSpan, time::Uptime},
    };
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("flow::phase=info")),
        )
        .with_timer(Uptime::default())
        .with_ansi(false)
        .with_thread_names(true)
        .with_span_events(FmtSpan::CLOSE)
        .with_writer(std::io::stderr)
        .try_init()
        .map_err(|error| anyhow::anyhow!("Could not initialize reader tracing: {error}"))
}

#[cfg(all(feature = "telemetry", target_arch = "wasm32"))]
pub fn init() -> anyhow::Result<()> {
    use flow_publication::document::__tracing as tracing;
    use tracing_subscriber::{Layer, layer::Context, prelude::*, registry::LookupSpan};
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = globalThis, js_name = flowTrace)]
        fn emit(phase: &str, name: &str);
    }
    // Browser timestamps span entry/exit on the same monotonic clock. Reuse
    // existing instrumentation; omit field values (URLs/document text) entirely.
    struct BrowserPhases;
    impl<S: tracing::Subscriber + for<'a> LookupSpan<'a>> Layer<S> for BrowserPhases {
        fn on_enter(&self, id: &tracing::span::Id, context: Context<'_, S>) {
            if let Some(span) = context.span(id) {
                emit("B", span.name());
            }
        }
        fn on_exit(&self, id: &tracing::span::Id, context: Context<'_, S>) {
            if let Some(span) = context.span(id) {
                emit("E", span.name());
            }
        }
        fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
            emit("i", event.metadata().name());
        }
    }
    tracing_subscriber::registry()
        .with(
            BrowserPhases.with_filter(tracing_subscriber::filter::filter_fn(|metadata| {
                metadata.target() == "flow::phase"
            })),
        )
        .try_init()
        .map_err(|error| anyhow::anyhow!("Could not initialize browser tracing: {error}"))
}

#[cfg(not(feature = "telemetry"))]
pub fn init() -> anyhow::Result<()> {
    Ok(())
}
