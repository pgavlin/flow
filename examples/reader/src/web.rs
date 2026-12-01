//! Browser-only shell. JavaScript supplies bounded uploads or fetched responses.
use crate::{Command, Event};
use anyhow::{Result, anyhow, ensure};
use std::cell::RefCell;
use wasm_bindgen::{JsCast, prelude::*};
use winit::{
    event_loop::EventLoopProxy, platform::web::WindowAttributesExtWebSys, window::WindowAttributes,
};

thread_local! { static PROXY: RefCell<Option<EventLoopProxy<Event>>> = const { RefCell::new(None) }; }
thread_local! {
    static SCROLL: RefCell<(Option<flow_publication::document::viewer::DocumentViewId>, u32, u32, bool)> = const { RefCell::new((None, 0, 0, false)) };
}
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = globalThis, js_name = flowScrollState)]
    fn publish_scroll(scope: u32, ack: u32, top: f32, height: f32, enabled: bool);
    #[wasm_bindgen(js_namespace = globalThis, js_name = flowPresentStrip)]
    fn show_strip(index: u32, top: f32, height: f32);
    #[wasm_bindgen(js_namespace = globalThis, js_name = flowPresentViewport)]
    fn show_viewport();
}
#[cfg(feature = "telemetry")]
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = globalThis, js_name = flowScrollDiagnostic)]
    fn emit_scroll_diagnostic(stage: &str, scope: u32, sequence: u32, position: f32);
}
/// Diagnostic-only numeric metadata; the JS sink discards it outside captures.
pub fn trace_scroll(stage: &str, scope: u32, sequence: u32, position: f32) {
    #[cfg(feature = "telemetry")]
    emit_scroll_diagnostic(stage, scope, sequence, position);
    #[cfg(not(feature = "telemetry"))]
    let _ = (stage, scope, sequence, position);
}
pub fn trace_paint(stage: &str, position: f32) {
    let (scope, sequence) = SCROLL.with(|state| {
        let state = state.borrow();
        (state.1, state.2)
    });
    trace_scroll(stage, scope, sequence, position);
}

pub fn scroll_scope() -> u32 {
    SCROLL.with(|state| state.borrow().1)
}
pub fn native_scroll_active() -> bool {
    SCROLL.with(|state| state.borrow().3)
}
pub fn scroll_is_current(scope: u32) -> bool {
    SCROLL.with(|state| {
        let state = state.borrow();
        state.1 == scope && state.3
    })
}
pub fn acknowledge_scroll(scope: u32, sequence: u32) {
    SCROLL.with(|state| {
        let mut state = state.borrow_mut();
        if state.1 == scope {
            state.2 = sequence;
        }
    });
}
/// Publish geometry only after engine preparation; DOM offsets are an input
/// projection, not a second document layout or persistent reading-state owner.
pub fn sync_scroll(
    window: &winit::window::Window,
    view: Option<flow_publication::document::viewer::DocumentViewId>,
    metrics: Option<(f32, f32)>,
    enabled: bool,
) {
    use winit::platform::web::WindowExtWebSys;
    let enabled = enabled && view.is_some() && metrics.is_some();
    let (scope, ack) = SCROLL.with(|state| {
        let mut state = state.borrow_mut();
        if state.0 != view || state.3 != enabled {
            *state = (view, state.1.wrapping_add(1), 0, enabled);
        }
        (state.1, state.2)
    });
    window.set_prevent_default(!enabled);
    let (top, height) = metrics.unwrap_or_default();
    publish_scroll(scope, ack, top, height, enabled);
}
#[wasm_bindgen]
pub fn scroll_document(scope: u32, sequence: u32, position: f32) {
    let view = SCROLL.with(|state| {
        let state = state.borrow();
        (state.1 == scope && state.3 && position.is_finite())
            .then_some(state.0)
            .flatten()
    });
    if let Some(view) = view {
        trace_scroll("wasm.enqueue", scope, sequence, position);
        send(Event::BrowserScroll {
            view,
            scope,
            sequence,
            position,
        });
    }
}

pub fn set_proxy(proxy: EventLoopProxy<Event>) {
    PROXY.with(|slot| *slot.borrow_mut() = Some(proxy));
}
fn send(event: Event) {
    PROXY.with(|slot| {
        if let Some(proxy) = slot.borrow().as_ref() {
            let _ = proxy.send_event(event);
        }
    });
}
fn document() -> Result<web_sys::Document> {
    web_sys::window()
        .and_then(|window| window.document())
        .ok_or_else(|| anyhow!("Browser document unavailable"))
}

#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
    console_error_panic_hook::set_once();
    crate::run().map_err(|error| JsValue::from_str(&format!("{error:#}")))
}
#[wasm_bindgen]
pub fn command(name: &str) {
    let action = match name {
        "open" => Command::Open,
        "back" => Command::Back,
        "previous" => Command::Previous,
        "next" => Command::Next,
        "smaller" => Command::Smaller,
        "larger" => Command::Larger,
        "mode" => Command::ToggleMode,
        _ => return,
    };
    send(Event::Command(action));
}
#[wasm_bindgen]
pub fn open_file(name: String, bytes: Vec<u8>) -> Result<(), JsValue> {
    ensure_size(bytes.len()).map_err(|error| JsValue::from_str(&error.to_string()))?;
    send(Event::OpenBytes { name, bytes });
    Ok(())
}
#[wasm_bindgen]
pub fn open_response(url: String, content_type: String, bytes: Vec<u8>) -> Result<(), JsValue> {
    ensure_size(bytes.len()).map_err(|error| JsValue::from_str(&error.to_string()))?;
    send(Event::OpenResponse {
        url,
        content_type,
        bytes,
    });
    Ok(())
}

/// The browser uses the same pure host URL resolver as desktop fetching.
#[wasm_bindgen]
pub struct UrlRequest(crate::book::UrlRequest);

#[wasm_bindgen]
impl UrlRequest {
    #[wasm_bindgen(getter)]
    pub fn request_url(&self) -> String {
        self.0.request_url.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn source_url(&self) -> String {
        self.0.source_url.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn wikipedia(&self) -> bool {
        self.0.wikipedia
    }
}

#[wasm_bindgen]
pub fn url_request(url: &str) -> Result<UrlRequest, JsValue> {
    crate::book::url_request(url)
        .map(UrlRequest)
        .map_err(|error| JsValue::from_str(&format!("{error:#}")))
}

/// Browser-only presentation of the engine's tightly packed, straight-alpha RGBA.
/// Native hosts retain softbuffer; the browser must not round-trip through XRGB.
pub struct CanvasPresenter {
    canvas: web_sys::HtmlCanvasElement,
    context: web_sys::CanvasRenderingContext2d,
    strips: [(
        web_sys::HtmlCanvasElement,
        web_sys::CanvasRenderingContext2d,
    ); 2],
    front: usize,
}
impl CanvasPresenter {
    pub fn new() -> Result<Self> {
        let (canvas, context) = Self::surface("reader")?;
        Ok(Self {
            canvas,
            context,
            strips: [Self::surface("strip-0")?, Self::surface("strip-1")?],
            front: 0,
        })
    }
    fn surface(
        id: &str,
    ) -> Result<(
        web_sys::HtmlCanvasElement,
        web_sys::CanvasRenderingContext2d,
    )> {
        let canvas = document()?
            .get_element_by_id(id)
            .ok_or_else(|| anyhow!("Missing reader canvas"))?
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .map_err(|_| anyhow!("Invalid reader canvas"))?;
        let context = canvas
            .get_context("2d")
            .map_err(|error| anyhow!("Cannot acquire canvas context: {error:?}"))?
            .ok_or_else(|| anyhow!("Canvas 2D is unavailable"))?
            .dyn_into::<web_sys::CanvasRenderingContext2d>()
            .map_err(|_| anyhow!("Invalid canvas context"))?;
        Ok((canvas, context))
    }

    pub fn present(&self, pixels: &flow_publication::document::pixels::PixelBuffer) -> Result<()> {
        Self::present_on(&self.canvas, &self.context, pixels)?;
        show_viewport();
        Ok(())
    }
    pub fn present_strip(
        &mut self,
        pixels: &flow_publication::document::pixels::PixelBuffer,
        top: f32,
        height: f32,
    ) -> Result<()> {
        let back = 1 - self.front;
        Self::present_on(&self.strips[back].0, &self.strips[back].1, pixels)?;
        show_strip(back as u32, top, height);
        self.front = back;
        Ok(())
    }
    fn present_on(
        canvas: &web_sys::HtmlCanvasElement,
        context: &web_sys::CanvasRenderingContext2d,
        pixels: &flow_publication::document::pixels::PixelBuffer,
    ) -> Result<()> {
        use flow_publication::document::pixels::PixelFormat;
        ensure!(
            pixels.format() == PixelFormat::Rgba8888,
            "Canvas requires RGBA pixels"
        );
        // Setting either dimension resets the canvas. Only resize when needed;
        // CSS size and input coordinates remain logical, independently of density.
        if canvas.width() != pixels.width() {
            canvas.set_width(pixels.width());
        }
        if canvas.height() != pixels.height() {
            canvas.set_height(pixels.height());
        }
        // Consume this view synchronously, without retaining it across buffer
        // mutation or WASM memory growth. No intermediate Rust framebuffer.
        let image = web_sys::ImageData::new_with_u8_clamped_array_and_sh(
            wasm_bindgen::Clamped(pixels.pixels()),
            pixels.width(),
            pixels.height(),
        )
        .map_err(|error| anyhow!("Cannot create canvas image: {error:?}"))?;
        context
            .put_image_data(&image, 0.0, 0.0)
            .map_err(|error| anyhow!("Cannot present canvas image: {error:?}"))
    }
}

fn ensure_size(size: usize) -> Result<()> {
    ensure!(
        size <= crate::book::MAX_INPUT,
        "File exceeds the 64 MiB demo limit"
    );
    Ok(())
}

pub fn mode(paginated: bool) {
    if let Ok(document) = document() {
        if let Some(button) = document.get_element_by_id("mode") {
            let _ = button.set_attribute("aria-pressed", if paginated { "true" } else { "false" });
        }
        for (command, label) in [
            (
                "previous",
                if paginated {
                    "Previous page"
                } else {
                    "Previous document"
                },
            ),
            (
                "next",
                if paginated {
                    "Next page"
                } else {
                    "Next document"
                },
            ),
        ] {
            if let Ok(Some(button)) = document.query_selector(&format!("[data-command={command}]"))
            {
                let _ = button.set_attribute("aria-label", label);
            }
        }
    }
}

pub fn logical_size() -> Option<(u32, u32)> {
    let canvas = document().ok()?.get_element_by_id("reader")?;
    Some((
        canvas.client_width().max(1) as u32,
        canvas.client_height().max(1) as u32,
    ))
}
pub fn pixel_ratio() -> Option<f64> {
    Some(web_sys::window()?.device_pixel_ratio())
}

pub fn window_attributes(attributes: WindowAttributes) -> Result<WindowAttributes> {
    let canvas = document()?
        .get_element_by_id("reader")
        .ok_or_else(|| anyhow!("Missing reader canvas"))?
        .dyn_into::<web_sys::HtmlCanvasElement>()
        .map_err(|_| anyhow!("Invalid reader canvas"))?;
    // CSS/ResizeObserver supplies the canvas size; do not set a desktop size.
    let mut attributes = attributes
        .with_canvas(Some(canvas))
        .with_prevent_default(true);
    attributes.inner_size = None;
    Ok(attributes)
}
pub fn pick_file() -> Result<()> {
    let input = document()?
        .get_element_by_id("file")
        .ok_or_else(|| anyhow!("Missing file input"))?
        .dyn_into::<web_sys::HtmlInputElement>()
        .map_err(|_| anyhow!("Invalid file input"))?;
    input.click();
    Ok(())
}
pub fn status(text: &str) {
    if let Ok(document) = document()
        && let Some(status) = document.get_element_by_id("status")
    {
        status.set_text_content(Some(text));
    }
}
pub fn open_external(url: &str) -> Result<()> {
    let opened = web_sys::window()
        .ok_or_else(|| anyhow!("No browser window"))?
        .open_with_url_and_target_and_features(url, "_blank", "noopener,noreferrer")
        .map_err(|_| anyhow!("Browser refused the external link"))?;
    // With noopener, browsers may return null even when successfully opened.
    let _ = opened;
    Ok(())
}
