//! Intentionally small desktop/web host. All I/O and platform lifecycle stay here.
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "This isolated example is a host application"
)]
mod backend;
mod book;
mod clicks;
mod gestures;
mod paging;
mod presentation;
use presentation::{PanAxis, PointerButtonInput};
mod telemetry;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(any(target_arch = "wasm32", test))]
mod web_strip;

use anyhow::{Result, anyhow, ensure};
use backend::{Backend, Job, Response};
use flow_publication::{
    document::{
        pixels::{PixelBuffer, PixelFormat},
        settings::ReadingMode,
        viewer::{FontResource, ViewerEffect},
    },
    reading_session::{
        LoadFailure, NavigationState, ReadingSession, ReadingSessionError, RequestId, SessionEffect,
    },
};
#[cfg(not(target_arch = "wasm32"))]
use std::num::NonZeroU32;
use std::{rc::Rc, sync::Arc};
use web_time::Instant;
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{ElementState, MouseButton, MouseScrollDelta, StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, ModifiersState, NamedKey},
    window::{Window, WindowId},
};

#[derive(Clone, Copy)]
enum Command {
    Open,
    Back,
    Previous,
    Next,
    Smaller,
    Larger,
    ToggleMode,
}
enum Event {
    #[cfg(not(target_arch = "wasm32"))]
    Response(Response),
    #[cfg(target_arch = "wasm32")]
    Command(Command),
    #[cfg(target_arch = "wasm32")]
    OpenBytes { name: String, bytes: Vec<u8> },
    #[cfg(target_arch = "wasm32")]
    OpenResponse {
        url: String,
        content_type: String,
        bytes: Vec<u8>,
    },
    #[cfg(target_arch = "wasm32")]
    Run(backend::QueuedJob),
    #[cfg(target_arch = "wasm32")]
    BrowserScroll {
        view: flow_publication::document::viewer::DocumentViewId,
        scope: u32,
        sequence: u32,
        position: f32,
    },
}

struct Display {
    // Drop the surface before its context/window.
    #[cfg(not(target_arch = "wasm32"))]
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    #[cfg(not(target_arch = "wasm32"))]
    _context: softbuffer::Context<Rc<Window>>,
    #[cfg(target_arch = "wasm32")]
    canvas: web::CanvasPresenter,
    #[cfg(target_arch = "wasm32")]
    strip: Option<web_strip::Strip>,
    window: Rc<Window>,
    pixels: PixelBuffer,
}
struct App {
    display: Option<Display>,
    backend: Backend,
    session: Option<presentation::DemoSession>,
    generation: u64,
    requested_generation: u64,
    opening: bool,
    status: String,
    title: String,
    fonts: Vec<FontResource>,
    started: Instant,
    modifiers: ModifiersState,
    touches: gestures::Touches,
    clicks: clicks::MouseClicks,
    touch_position: Option<(f32, f32)>,
    mouse_position: Option<(f32, f32)>,
    poll_again: bool,
    presentation_stamp: Option<presentation::PresentationStamp>,
    paging: paging::Paging,
    last_error: Option<String>,
    #[cfg(feature = "telemetry")]
    window_ready_at: Option<Instant>,
    #[cfg(feature = "telemetry")]
    pending_first_paint: Option<(u64, Instant)>,
}

pub fn run() -> Result<()> {
    telemetry::init()?;
    let _span = telemetry::phase_span!("flow.reader.startup");
    let event_loop = EventLoop::<Event>::with_user_event().build()?;
    #[cfg(target_arch = "wasm32")]
    web::set_proxy(event_loop.create_proxy());
    let backend = Backend::new(event_loop.create_proxy())?;
    backend.submit(Job::OpenBytes {
        generation: 0,
        name: "Welcome.md".into(),
        bytes: book::WELCOME.as_bytes().to_vec(),
    })?;
    let app = App {
        display: None,
        backend,
        session: None,
        generation: 0,
        requested_generation: 0,
        opening: false,
        status: "Opening…".into(),
        title: "flow demo".into(),
        fonts: demo_fonts(),
        started: Instant::now(),
        modifiers: ModifiersState::empty(),
        touches: Default::default(),
        clicks: Default::default(),
        touch_position: None,
        mouse_position: None,
        poll_again: false,
        presentation_stamp: None,
        paging: paging::Paging::default(),
        last_error: None,
        #[cfg(feature = "telemetry")]
        window_ready_at: None,
        #[cfg(feature = "telemetry")]
        pending_first_paint: None,
    };
    #[cfg(feature = "telemetry")]
    drop(_span);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut app = app;
        event_loop.run_app(&mut app)?;
    }
    #[cfg(target_arch = "wasm32")]
    {
        use winit::platform::web::EventLoopExtWebSys;
        event_loop.spawn_app(app);
    }
    Ok(())
}

impl App {
    fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
        if let Some(display) = &self.display {
            display.window.set_title(&format!(
                "flow — {}",
                self.status.chars().take(180).collect::<String>()
            ));
        }
        #[cfg(target_arch = "wasm32")]
        web::status(&self.status);
    }
    fn error(&mut self, error: impl std::fmt::Display) {
        self.last_error = Some(error.to_string());
        self.set_status(format!("Error: {error}"));
    }
    fn reading_status(&mut self) {
        let Some(session) = &self.session else {
            return;
        };
        if self.opening || !session.viewer().has_document() {
            return;
        }
        let mut status = self.title.clone();
        if let Some((index, total)) = session.reading_order_position() {
            status.push_str(&format!(" — doc {index}/{total}"));
        }
        if session.settings().reading_mode == ReadingMode::Paginated {
            if let Some((page, total)) = session.viewer().paginated_page_metrics() {
                status.push_str(&format!(" · page {page}/{total}"));
            }
        } else {
            status.push_str(" · continuous");
        }
        #[cfg(target_arch = "wasm32")]
        web::mode(session.settings().reading_mode == ReadingMode::Paginated);
        if let Some(error) = &self.last_error {
            status.push_str(&format!(" — Error: {error}"));
        }
        self.set_status(status);
    }
    fn redraw(&self) {
        if let Some(display) = &self.display {
            display.window.request_redraw();
        }
    }
    fn begin_open(&mut self) -> Option<u64> {
        if self.opening {
            return None;
        }
        self.requested_generation = self.requested_generation.checked_add(1)?;
        self.opening = true;
        #[cfg(target_arch = "wasm32")]
        self.sync_browser_scroll();
        #[cfg(feature = "telemetry")]
        {
            self.pending_first_paint = Some((self.requested_generation, Instant::now()));
        }
        telemetry::phase_event!(
            "flow.reader.open_submitted",
            milestone = "open_submitted",
            generation = self.requested_generation
        );
        self.last_error = None;
        self.set_status("Opening…");
        Some(self.requested_generation)
    }
    fn submit_open(&mut self, job: Job) -> Result<()> {
        let result = self.backend.submit(job);
        if result.is_err() {
            self.opening = false;
        }
        result
    }
    #[cfg(target_arch = "wasm32")]
    fn sync_browser_scroll(&self) {
        if let Some(display) = &self.display {
            let session = self.session.as_ref();
            web::sync_scroll(
                &display.window,
                session.and_then(|s| s.viewer().document_view_id()),
                session.and_then(|s| s.viewer().continuous_scroll_metrics()),
                !self.opening && session.is_some_and(|s| !s.has_overlay()),
            );
        }
    }
    fn cancel_input(&mut self) {
        #[cfg(target_arch = "wasm32")]
        if let Some(display) = &self.display {
            web::sync_scroll(&display.window, None, None, false);
        }
        self.touches.cancel();
        self.clicks.cancel();
        self.touch_position = None;
        if let Some(session) = &mut self.session {
            session.cancel_pending_interaction();
        }
    }
    fn command(&mut self, command: Command) -> Result<()> {
        self.cancel_input();
        if matches!(command, Command::Open) {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(generation) = self.begin_open() {
                self.submit_open(Job::OpenPath {
                    generation,
                    path: None,
                })?;
            }
            #[cfg(target_arch = "wasm32")]
            web::pick_file()?;
            return Ok(());
        }
        let Some(session) = &mut self.session else {
            return Ok(());
        };
        match command {
            Command::Back => {
                self.paging.reset();
                session.go_back()?;
            }
            Command::Previous => self.paging.turn(session, -1)?,
            Command::Next => self.paging.turn(session, 1)?,
            Command::ToggleMode => {
                self.paging.cancel_tail();
                let mode = if session.settings().reading_mode == ReadingMode::Continuous {
                    ReadingMode::Paginated
                } else {
                    ReadingMode::Continuous
                };
                session.set_reading_mode(mode);
            }
            Command::Smaller | Command::Larger => {
                let delta = if matches!(command, Command::Smaller) {
                    -1.0
                } else {
                    1.0
                };
                let size = (session.settings().font_size + delta).clamp(8.0, 36.0);
                session.set_font_size(size);
            }
            Command::Open => unreachable!(),
        }
        self.pump()
    }
    fn pump(&mut self) -> Result<()> {
        let Some(session) = &mut self.session else {
            return Ok(());
        };
        let effects = session.take_effects()?;
        let stamp = session.presentation_stamp();
        if self.presentation_stamp != Some(stamp) {
            self.presentation_stamp = Some(stamp);
            self.touches.cancel();
            self.clicks.cancel();
            self.touch_position = None;
        }
        for effect in effects {
            let work = match effect {
                SessionEffect::LoadDocument(request) => Some((
                    request.id,
                    Job::Document {
                        generation: self.generation,
                        request,
                    },
                )),
                SessionEffect::LoadResource(request) => Some((
                    request.id,
                    Job::Resource {
                        generation: self.generation,
                        request,
                    },
                )),
                SessionEffect::ResolveLink {
                    id, destination, ..
                } => Some((
                    id,
                    Job::Link {
                        generation: self.generation,
                        id,
                        destination,
                    },
                )),
                SessionEffect::ResolvePublication { id, .. } => {
                    self.fail(id, "The demo has only one open publication".into());
                    None
                }
                SessionEffect::OpenExternal(reference) => {
                    self.open_external(&reference)?;
                    None
                }
                SessionEffect::NavigationFinished { id, state } => {
                    self.clicks.cancel();
                    if let Some(session) = &self.session {
                        self.paging.finished(id, &state, session);
                    }
                    match state {
                        NavigationState::Failed(failure) => self.error(failure.message()),
                        NavigationState::Ready { .. } => {
                            self.last_error = None;
                            self.reading_status();
                        }
                        _ => (),
                    }
                    self.redraw();
                    None
                }
                SessionEffect::Viewer(ViewerEffect::Redraw) => {
                    self.redraw();
                    None
                }
                SessionEffect::Viewer(_) => None,
                SessionEffect::ContinueWork => {
                    self.poll_again = true;
                    None
                }
                SessionEffect::PublicationPaginationChanged
                | SessionEffect::CancelRequest(_)
                | SessionEffect::Reprioritize { .. } => None,
            };
            if let Some((id, work)) = work
                && let Err(error) = self.backend.submit(work)
            {
                self.fail(id, error.to_string());
            }
        }
        #[cfg(target_arch = "wasm32")]
        self.sync_browser_scroll();
        Ok(())
    }
    fn fail(&mut self, id: RequestId, error: String) {
        if let Some(session) = &mut self.session
            && matches!(
                session.fail_request(id, LoadFailure::new(&error)),
                Err(ReadingSessionError::StaleRequest)
            )
        {
            return;
        }
        self.error(error);
    }
    fn supplied(&mut self, id: RequestId, result: Result<(), ReadingSessionError>) {
        if let Err(error) = result
            && !matches!(error, ReadingSessionError::StaleRequest)
        {
            self.fail(id, error.to_string());
        }
    }
    fn response(&mut self, response: Response) -> Result<()> {
        match response {
            Response::Opened { generation, result } => {
                if generation != self.requested_generation
                    && !(generation == 0 && self.session.is_none())
                {
                    return Ok(());
                }
                if generation == self.requested_generation {
                    self.opening = false;
                }
                match result {
                    Ok(Some((title, model))) => {
                        let _span = telemetry::phase_span!(
                            "flow.reader.install_publication",
                            generation = generation
                        );
                        let start = model
                            .start()
                            .ok_or_else(|| anyhow!("Publication has no start"))?;
                        let mut settings = self
                            .session
                            .as_ref()
                            .map(|session| session.settings().clone())
                            .unwrap_or_default();
                        settings.rendering.body_fonts = vec!["Literata".into()];
                        settings.rendering.code_fonts = vec!["Fira Code".into()];
                        let mut session = ReadingSession::new(settings);
                        // No speculative imports or whole-book pagination in this demo.
                        session.set_background_request_limit(0);
                        session.set_cache_limits(2, 2);
                        for font in &self.fonts {
                            ensure!(
                                session.register_font_resource(font.clone()),
                                "Invalid demo font"
                            );
                        }
                        if let Some(display) = &self.display {
                            let (width, height) = viewport(&display.window);
                            session.resize((width, height));
                        }
                        let handle = session.register_publication(model)?;
                        session.open_target(handle, start)?;
                        self.generation = generation;
                        self.paging.reset();
                        self.last_error = None;
                        self.session = Some(presentation::DemoSession::new(session, &self.fonts));
                        self.title = title;
                        self.set_status("Loading document…");
                        self.redraw();
                    }
                    Ok(None) => self.set_status(self.title.clone()),
                    Err(error) => self.error(error),
                }
            }
            Response::Document {
                generation,
                id,
                result,
            } if generation == self.generation => match result {
                Ok(document) => {
                    let _span = telemetry::phase_span!(
                        "flow.reader.install_document",
                        generation = generation
                    );
                    if let Some(session) = &mut self.session {
                        let result = session.provide_document(id, document);
                        self.supplied(id, result);
                    }
                }
                Err(error) => self.fail(id, error),
            },
            Response::Resource {
                generation,
                id,
                result,
            } if generation == self.generation => match result {
                Ok(resource) => {
                    if let Some(session) = &mut self.session {
                        let result = session.provide_resource(id, resource);
                        self.supplied(id, result);
                    }
                }
                Err(error) => self.fail(id, error),
            },
            Response::Link {
                generation,
                id,
                result,
            } if generation == self.generation => match result {
                Ok(target) => {
                    if let Some(session) = &mut self.session {
                        let result = session.provide_link_target(id, target);
                        self.supplied(id, result);
                    }
                }
                Err(error) => self.fail(id, error),
            },
            _ => (), // Results from a replaced open document are never installed.
        }
        self.pump()
    }
    fn open_external(&self, reference: &str) -> Result<()> {
        let url = book::external_url(reference)?;
        #[cfg(not(target_arch = "wasm32"))]
        webbrowser::open(url.as_str())?;
        #[cfg(target_arch = "wasm32")]
        web::open_external(url.as_str())?;
        Ok(())
    }
    #[cfg(target_arch = "wasm32")]
    fn paint_strip(&mut self) -> Result<bool> {
        let (Some(display), Some(session)) = (&mut self.display, &mut self.session) else {
            return Ok(false);
        };
        if self.opening
            || session.has_overlay()
            || session.settings().reading_mode != ReadingMode::Continuous
        {
            display.strip = None;
            return Ok(false);
        }
        let (width, height) = viewport(&display.window);
        let scale = render_scale(&display.window);
        if !session.prepare_strip_scene(width, height) {
            display.strip = None;
            return Ok(false);
        }
        self.paging.before_paint(session);
        let Some((position, extent)) = session.viewer().continuous_scroll_metrics() else {
            return Ok(false);
        };
        web::sync_scroll(
            &display.window,
            session.viewer().document_view_id(),
            Some((position, extent)),
            true,
        );
        let key = web_strip::Key {
            scope: web::scroll_scope(),
            revisions: session.viewer().revisions(),
            width,
            viewport: height,
            scale,
            extent,
        };
        if display
            .strip
            .is_some_and(|strip| strip.reusable(key, position))
        {
            return Ok(true);
        }
        let Some(mut strip) = web_strip::Strip::plan(key, position) else {
            display.strip = None;
            return Ok(false);
        };
        let (raster_width, raster_height) =
            flow_publication::document::render::render_surface_size(
                width as f32,
                strip.height,
                scale,
            )?;
        display.pixels.resize(raster_width, raster_height)?;
        {
            let _render = telemetry::phase_span!(
                "flow.reader.render",
                width = width as u64,
                height = strip.height as u64
            );
            web::trace_paint("paint.begin", position);
            session.render_continuous_region_into(
                &mut display.pixels.surface_mut(),
                width,
                strip.top,
                strip.height,
                scale,
            )?;
        }
        let _present = telemetry::phase_span!("flow.reader.present");
        display
            .canvas
            .present_strip(&display.pixels, strip.top, strip.height)?;
        strip.key.revisions = session.viewer().revisions();
        strip.key.revisions.position = 0;
        display.strip = Some(strip);
        web::trace_paint("paint.end", position);
        Ok(true)
    }
    fn paint(&mut self) -> Result<()> {
        let _span = telemetry::phase_span!("flow.reader.paint", generation = self.generation);
        #[cfg(target_arch = "wasm32")]
        if self.paint_strip()? {
            #[cfg(feature = "telemetry")]
            self.record_first_content();
            self.reading_status();
            return self.pump();
        }
        let Some(display) = &mut self.display else {
            return Ok(());
        };
        let (logical_width, logical_height) = viewport(&display.window);
        let scale = render_scale(&display.window);
        let (raster_width, raster_height) =
            flow_publication::document::render::render_surface_size(
                logical_width as f32,
                logical_height as f32,
                scale,
            )?;
        #[cfg(not(target_arch = "wasm32"))]
        let size = display.window.inner_size();
        #[cfg(not(target_arch = "wasm32"))]
        let (Some(width), Some(height)) =
            (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        else {
            return Ok(());
        };
        ensure!(
            u64::from(raster_width) * u64::from(raster_height) <= 16 * 1024 * 1024,
            "Window exceeds demo's 16 megapixel limit"
        );
        #[cfg(not(target_arch = "wasm32"))]
        display
            .surface
            .resize(width, height)
            .map_err(|error| anyhow!("{error}"))?;
        // Document and media rendering clear their own targets. Only allocate
        // here; clearing again adds a full-frame pixel pass before every paint.
        display.pixels.resize(raster_width, raster_height)?;
        if let Some(session) = &mut self.session
            && session.viewer().has_document()
        {
            session.resize((logical_width, logical_height));
            self.paging.before_paint(session);
            let _span = telemetry::phase_span!(
                "flow.reader.render",
                generation = self.generation,
                width = logical_width as u64,
                height = logical_height as u64
            );
            #[cfg(target_arch = "wasm32")]
            if let Some((position, _)) = session.viewer().continuous_scroll_metrics() {
                web::trace_paint("paint.begin", position);
            }
            session.render_into(
                &mut display.pixels.surface_mut(),
                logical_width,
                logical_height,
                scale,
            )?;
        } else {
            display.pixels.surface_mut().clear([255; 3]);
        }
        let _present = telemetry::phase_span!("flow.reader.present");
        #[cfg(target_arch = "wasm32")]
        {
            display.canvas.present(&display.pixels)?;
            if let Some((position, _)) = self
                .session
                .as_ref()
                .and_then(|s| s.viewer().continuous_scroll_metrics())
            {
                web::trace_paint("paint.end", position);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut buffer = display
                .surface
                .buffer_mut()
                .map_err(|error| anyhow!("{error}"))?;
            pack_pixels(&display.pixels, &mut buffer, size.width as usize);
            buffer.present().map_err(|error| anyhow!("{error}"))?;
        }
        #[cfg(feature = "telemetry")]
        drop(_present);
        #[cfg(feature = "telemetry")]
        self.record_first_content();
        self.reading_status();
        self.pump()
    }
    #[cfg(feature = "telemetry")]
    fn record_first_content(&mut self) {
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.viewer().has_document())
            && self
                .pending_first_paint
                .as_ref()
                .is_some_and(|(generation, _)| *generation == self.generation)
        {
            let (generation, opened_at) = self.pending_first_paint.take().unwrap();
            telemetry::phase_event!(
                "flow.reader.first_content",
                milestone = "first_content",
                generation = generation,
                open_ms = opened_at.elapsed().as_secs_f64() * 1000.0,
                window_ms = self
                    .window_ready_at
                    .map(|time| time.elapsed().as_secs_f64() * 1000.0)
            );
        }
    }
    fn keyboard(&mut self, key: &Key) -> Result<()> {
        let command = self.modifiers.control_key() || self.modifiers.super_key();
        let paginated = self
            .session
            .as_ref()
            .is_some_and(|session| session.settings().reading_mode == ReadingMode::Paginated);
        if let Some(session) = &mut self.session {
            use presentation::OverlayKey;
            let overlay_key = match key {
                Key::Named(NamedKey::Escape) => Some(OverlayKey::Escape),
                Key::Named(NamedKey::Tab) => Some(OverlayKey::Tab {
                    reverse: self.modifiers.shift_key(),
                }),
                Key::Named(NamedKey::Enter | NamedKey::Space) => Some(OverlayKey::Activate),
                Key::Named(NamedKey::ArrowLeft) => Some(OverlayKey::Left),
                Key::Named(NamedKey::ArrowRight) => Some(OverlayKey::Right),
                Key::Named(NamedKey::ArrowUp) => Some(OverlayKey::Up),
                Key::Named(NamedKey::ArrowDown) => Some(OverlayKey::Down),
                Key::Character(v) if matches!(v.as_str(), "+" | "=") => Some(OverlayKey::ZoomIn),
                Key::Character(v) if v.as_str() == "-" => Some(OverlayKey::ZoomOut),
                Key::Character(v) if v.as_str() == "0" => Some(OverlayKey::Reset),
                _ => None,
            };
            if session.has_overlay() {
                if let Some(key) = overlay_key {
                    session.overlay_key(key);
                }
                return self.pump();
            }
            if *key == Key::Named(NamedKey::ContextMenu)
                || (*key == Key::Named(NamedKey::F10) && self.modifiers.shift_key())
            {
                session.context_menu(None);
                return self.pump();
            }
            if *key == Key::Named(NamedKey::Enter) {
                session.activate_focused();
                return self.pump();
            }
            match key {
                Key::Named(NamedKey::Tab) => {
                    session.focus_adjacent(if self.modifiers.shift_key() { -1 } else { 1 }, false);
                    return self.pump();
                }
                Key::Named(NamedKey::Escape) => {
                    session.clear_focus();
                    return self.pump();
                }
                Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight)
                    if !self.modifiers.alt_key() =>
                {
                    let delta = if *key == Key::Named(NamedKey::ArrowLeft) {
                        -40.0
                    } else {
                        40.0
                    };
                    if session.scroll_focused_horizontal(delta) {
                        return self.pump();
                    }
                }
                _ => (),
            }
        }
        let action = match key {
            Key::Character(value) if !command && value.eq_ignore_ascii_case("p") => {
                Some(Command::ToggleMode)
            }
            Key::Named(NamedKey::PageDown | NamedKey::ArrowDown) if paginated => {
                Some(Command::Next)
            }
            Key::Named(NamedKey::PageUp | NamedKey::ArrowUp) if paginated => {
                Some(Command::Previous)
            }
            Key::Named(NamedKey::Space) if paginated => Some(if self.modifiers.shift_key() {
                Command::Previous
            } else {
                Command::Next
            }),
            Key::Character(value) if command && value.eq_ignore_ascii_case("o") => {
                Some(Command::Open)
            }
            Key::Character(value) if command && matches!(value.as_str(), "+" | "=") => {
                Some(Command::Larger)
            }
            Key::Character(value) if command && value.as_str() == "-" => Some(Command::Smaller),
            Key::Named(NamedKey::ArrowLeft) if self.modifiers.alt_key() => Some(Command::Back),
            Key::Named(NamedKey::Backspace) => Some(Command::Back),
            Key::Named(NamedKey::ArrowLeft) => Some(Command::Previous),
            Key::Named(NamedKey::ArrowRight) => Some(Command::Next),
            _ => None,
        };
        if let Some(action) = action {
            return self.command(action);
        }
        if let Some(session) = &mut self.session {
            let height = session.viewer().viewport_size().1 as f32;
            let delta = match key {
                Key::Named(NamedKey::PageDown) => Some(height * 0.8),
                Key::Named(NamedKey::PageUp) => Some(-height * 0.8),
                Key::Named(NamedKey::ArrowDown) => Some(40.0),
                Key::Named(NamedKey::ArrowUp) => Some(-40.0),
                Key::Named(NamedKey::Space) => Some(
                    height
                        * if self.modifiers.shift_key() {
                            -0.8
                        } else {
                            0.8
                        },
                ),
                _ => None,
            };
            if let Some(delta) = delta {
                session.scroll_by(delta);
            }
        }
        self.pump()
    }
}

impl ApplicationHandler<Event> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.display.is_some() {
            return;
        }
        let _span = telemetry::phase_span!("flow.reader.create_window");
        let result = (|| -> Result<Display> {
            let attributes = Window::default_attributes()
                .with_title("flow demo")
                .with_inner_size(LogicalSize::new(632, 840));
            #[cfg(target_arch = "wasm32")]
            let attributes = web::window_attributes(attributes)?;
            let window = Rc::new(event_loop.create_window(attributes)?);
            #[cfg(not(target_arch = "wasm32"))]
            let context =
                softbuffer::Context::new(window.clone()).map_err(|error| anyhow!("{error}"))?;
            #[cfg(not(target_arch = "wasm32"))]
            let surface = softbuffer::Surface::new(&context, window.clone())
                .map_err(|error| anyhow!("{error}"))?;
            Ok(Display {
                #[cfg(not(target_arch = "wasm32"))]
                surface,
                #[cfg(not(target_arch = "wasm32"))]
                _context: context,
                #[cfg(target_arch = "wasm32")]
                canvas: web::CanvasPresenter::new()?,
                #[cfg(target_arch = "wasm32")]
                strip: None,
                window,
                #[cfg(not(target_arch = "wasm32"))]
                pixels: PixelBuffer::default(),
                #[cfg(target_arch = "wasm32")]
                pixels: PixelBuffer::with_format(PixelFormat::Rgba8888),
            })
        })();
        match result {
            Ok(display) => {
                self.display = Some(display);
                #[cfg(feature = "telemetry")]
                {
                    self.window_ready_at = Some(Instant::now());
                }
                telemetry::phase_event!("flow.reader.window_ready", milestone = "window_ready");
                self.set_status(self.status.clone());
                self.redraw();
            }
            Err(error) => {
                self.error(error);
                event_loop.exit();
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.requested_generation == 0
            && let Some(path) = std::env::args_os().nth(1)
            && let Some(generation) = self.begin_open()
        {
            let location = path.to_string_lossy();
            let job = if book::external_url(&location).is_ok() {
                Job::OpenUrl {
                    generation,
                    url: location.into_owned(),
                }
            } else {
                Job::OpenPath {
                    generation,
                    path: Some(path.into()),
                }
            };
            if let Err(error) = self.submit_open(job) {
                self.opening = false;
                self.error(error);
            }
        }
    }
    fn suspended(&mut self, _: &ActiveEventLoop) {
        self.display = None;
    }
    fn new_events(&mut self, _: &ActiveEventLoop, _: StartCause) {
        if let Err(error) = self.pump() {
            self.error(error);
        }
    }
    fn user_event(&mut self, _: &ActiveEventLoop, event: Event) {
        let result = match event {
            #[cfg(not(target_arch = "wasm32"))]
            Event::Response(response) => self.response(response),
            #[cfg(target_arch = "wasm32")]
            Event::Run(job) => {
                let response = self.backend.run(job);
                self.response(response)
            }
            #[cfg(target_arch = "wasm32")]
            Event::Command(command) => self.command(command),
            #[cfg(target_arch = "wasm32")]
            Event::BrowserScroll {
                view,
                scope,
                sequence,
                position,
            } => {
                web::trace_scroll("wasm.receive", scope, sequence, position);
                if web::scroll_is_current(scope)
                    && !self.opening
                    && let Some(session) = &mut self.session
                    && session.viewer().document_view_id() == Some(view)
                    && !session.has_overlay()
                    && session.settings().reading_mode == ReadingMode::Continuous
                {
                    web::acknowledge_scroll(scope, sequence);
                    session.set_continuous_scroll_position(position);
                    web::trace_scroll(
                        "wasm.applied",
                        scope,
                        sequence,
                        session
                            .viewer()
                            .continuous_scroll_metrics()
                            .map_or(position, |m| m.0),
                    );
                } else {
                    web::trace_scroll("wasm.rejected", scope, sequence, position);
                }
                self.redraw();
                self.pump()
            }
            #[cfg(target_arch = "wasm32")]
            Event::OpenResponse {
                url,
                content_type,
                bytes,
            } => {
                if let Some(generation) = self.begin_open() {
                    self.submit_open(Job::OpenResponse {
                        generation,
                        url,
                        content_type,
                        bytes,
                    })
                } else {
                    Ok(())
                }
            }
            #[cfg(target_arch = "wasm32")]
            Event::OpenBytes { name, bytes } => {
                if let Some(generation) = self.begin_open() {
                    self.submit_open(Job::OpenBytes {
                        generation,
                        name,
                        bytes,
                    })
                } else {
                    Ok(())
                }
            }
        };
        if let Err(error) = result {
            self.opening = false;
            self.error(error);
        }
    }
    fn window_event(&mut self, event_loop: &ActiveEventLoop, window: WindowId, event: WindowEvent) {
        if self
            .display
            .as_ref()
            .is_none_or(|display| display.window.id() != window)
        {
            return;
        }
        let result = (|| -> Result<()> {
            match event {
                WindowEvent::CloseRequested => event_loop.exit(),
                WindowEvent::RedrawRequested => self.paint()?,
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                    self.cancel_input();
                    self.redraw();
                }
                WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
                WindowEvent::KeyboardInput { event, .. }
                    if event.state == ElementState::Pressed =>
                {
                    if !matches!(
                        event.logical_key,
                        Key::Named(
                            NamedKey::Shift | NamedKey::Control | NamedKey::Alt | NamedKey::Super
                        )
                    ) {
                        self.cancel_input();
                    }
                    self.keyboard(&event.logical_key)?
                }
                #[cfg(not(target_arch = "wasm32"))]
                WindowEvent::DroppedFile(path) => {
                    if let Some(generation) = self.begin_open() {
                        self.submit_open(Job::OpenPath {
                            generation,
                            path: Some(path),
                        })?;
                    }
                }
                WindowEvent::Focused(false) => {
                    self.clicks.cancel();
                    self.touches.cancel();
                    self.touch_position = None;
                    if let Some(session) = &mut self.session {
                        session.cancel_pending_interaction();
                    }
                }
                event => {
                    let scale = self
                        .display
                        .as_ref()
                        .expect("checked display")
                        .window
                        .scale_factor();
                    let now = self.started.elapsed();
                    if let Some(session) = &mut self.session {
                        match event {
                            WindowEvent::PinchGesture { delta, .. } => {
                                if delta.is_finite() {
                                    let focal = self.mouse_position.unwrap_or((
                                        session.viewer().viewport_size().0 as f32 * 0.5,
                                        session.viewer().viewport_size().1 as f32 * 0.5,
                                    ));
                                    session
                                        .zoom_media((delta as f32).exp().clamp(0.1, 10.0), focal);
                                }
                            }
                            WindowEvent::PanGesture { delta, .. } => {
                                session.pan_media((delta.x / scale as f32, delta.y / scale as f32));
                            }
                            WindowEvent::MouseWheel { delta, .. } => {
                                let (x, y) = match delta {
                                    MouseScrollDelta::LineDelta(x, y) => (-x * 44.0, -y * 44.0),
                                    MouseScrollDelta::PixelDelta(position) => {
                                        ((-position.x / scale) as f32, (-position.y / scale) as f32)
                                    }
                                };
                                if session.has_overlay() {
                                    let focal = self.mouse_position.unwrap_or((
                                        session.viewer().viewport_size().0 as f32 * 0.5,
                                        session.viewer().viewport_size().1 as f32 * 0.5,
                                    ));
                                    session.zoom_media((-y * 0.01).exp().clamp(0.1, 10.0), focal);
                                    self.paging.cancel_tail();
                                } else if x.abs() > y.abs() && session.wheel_horizontal(x) {
                                    self.paging.cancel_tail();
                                } else {
                                    #[cfg(target_arch = "wasm32")]
                                    let native = web::native_scroll_active() && y.abs() >= x.abs();
                                    #[cfg(not(target_arch = "wasm32"))]
                                    let native = false;
                                    if !native {
                                        self.paging.wheel(session, y)?;
                                    }
                                }
                            }
                            WindowEvent::CursorMoved { position, .. } => {
                                self.mouse_position = Some((
                                    (position.x / scale) as f32,
                                    (position.y / scale) as f32,
                                ));
                                self.clicks.moved(self.mouse_position);
                                session.pointer_moved(self.mouse_position);
                            }
                            WindowEvent::MouseInput {
                                state: ElementState::Pressed,
                                button: MouseButton::Right,
                                ..
                            } => {
                                self.clicks.cancel();
                                self.paging.cancel_tail();
                                session.context_menu(self.mouse_position);
                            }
                            WindowEvent::CursorLeft { .. } => {
                                self.clicks.cancel();
                                session.pointer_moved(None);
                            }
                            WindowEvent::MouseInput {
                                state,
                                button: MouseButton::Left,
                                ..
                            } => {
                                if state == ElementState::Pressed {
                                    self.paging.cancel_tail();
                                }
                                let click_count = if state == ElementState::Pressed {
                                    self.clicks
                                        .press(self.mouse_position, now, clicks::interval())
                                } else {
                                    self.clicks.release(now)
                                };
                                session.pointer_button(
                                    PointerButtonInput {
                                        pressed: state == ElementState::Pressed,
                                        click_count,
                                        extend_selection: self.modifiers.shift_key(),
                                    },
                                    now,
                                );
                            }
                            WindowEvent::Touch(touch) => {
                                self.clicks.cancel();
                                let point = (
                                    (touch.location.x / scale) as f32,
                                    (touch.location.y / scale) as f32,
                                );
                                let events = self.touches.input(touch.id, touch.phase, point, now);
                                if self.touches.is_multi()
                                    || touch.phase == winit::event::TouchPhase::Cancelled
                                {
                                    session.cancel_media_tap();
                                }
                                for event in events {
                                    use gestures::Gesture;
                                    match event {
                                        Gesture::Begin(p) => {
                                            self.touch_position = Some(p);
                                            session.begin_pan(p.0, p.1);
                                        }
                                        Gesture::Pan(p) => {
                                            if self.touches.is_multi() {
                                                session.pan_media(p);
                                            } else {
                                                let last =
                                                    self.touch_position.replace(p).unwrap_or(p);
                                                let captured = session.pan_to(p.0, p.1);
                                                if !captured
                                                    && !session.has_overlay()
                                                    && session.pan_axis() == Some(PanAxis::Vertical)
                                                    && session.settings().reading_mode
                                                        == ReadingMode::Continuous
                                                {
                                                    session.scroll_by(last.1 - p.1);
                                                }
                                            }
                                        }
                                        Gesture::Zoom { factor, focal } => {
                                            session.zoom_media(factor, focal);
                                        }
                                        Gesture::Context(p) => {
                                            self.paging.cancel_tail();
                                            session.context_menu(Some(p));
                                        }
                                        Gesture::Tap(p) => {
                                            session.end_pan();
                                            self.paging.cancel_tail();
                                            if !session.primary_tap_at(p, now) {
                                                session.pointer_moved(Some(p));
                                                session.pointer_button(
                                                    PointerButtonInput {
                                                        pressed: true,
                                                        click_count: 1,
                                                        extend_selection: false,
                                                    },
                                                    now,
                                                );
                                                session.pointer_button(
                                                    PointerButtonInput {
                                                        pressed: false,
                                                        click_count: 1,
                                                        extend_selection: false,
                                                    },
                                                    now,
                                                );
                                            }
                                        }
                                        Gesture::End { delta } => {
                                            let axis = session.pan_axis();
                                            let captured = session.pan_to(point.0, point.1);
                                            session.end_pan();
                                            let delta = if axis == Some(PanAxis::Horizontal) {
                                                delta.0
                                            } else {
                                                delta.1
                                            };
                                            if !captured
                                                && !session.has_overlay()
                                                && session.settings().reading_mode
                                                    == ReadingMode::Paginated
                                                && delta.abs() >= 40.0
                                            {
                                                self.paging.turn(
                                                    session,
                                                    if delta > 0.0 { 1 } else { -1 },
                                                )?;
                                            }
                                        }
                                        Gesture::Cancel => {
                                            session.end_pan();
                                            self.touch_position = None;
                                        }
                                    }
                                }
                            }
                            _ => (),
                        }
                    }
                }
            }
            self.pump()
        })();
        if let Err(error) = result {
            self.error(error);
        }
    }
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(gestures::Gesture::Context(p)) = self.touches.tick(self.started.elapsed()) {
            if let Some(session) = &mut self.session {
                self.paging.cancel_tail();
                session.context_menu(Some(p));
            }
            if let Err(error) = self.pump() {
                self.error(error);
            }
        }
        let now = self.started.elapsed();
        if let Some(session) = &mut self.session {
            session.advance_selection(now);
        }
        if let Err(error) = self.pump() {
            self.error(error);
        }
        let deadline = self
            .touches
            .deadline()
            .into_iter()
            .chain(
                self.session
                    .as_ref()
                    .and_then(|s| s.selection_deadline(now)),
            )
            .min();
        let control = if std::mem::take(&mut self.poll_again) {
            ControlFlow::Poll
        } else if let Some(deadline) = deadline {
            ControlFlow::WaitUntil(self.started + deadline)
        } else {
            ControlFlow::Wait
        };
        event_loop.set_control_flow(control);
    }
}

fn viewport(window: &Window) -> (u32, u32) {
    #[cfg(target_arch = "wasm32")]
    if let Some(size) = web::logical_size() {
        return size;
    }
    logical_extent(window.inner_size(), window.scale_factor())
}
fn logical_extent(size: winit::dpi::PhysicalSize<u32>, scale: f64) -> (u32, u32) {
    (
        (size.width as f64 / scale).ceil().max(1.0) as u32,
        (size.height as f64 / scale).ceil().max(1.0) as u32,
    )
}
fn render_scale(window: &Window) -> f32 {
    #[cfg(target_arch = "wasm32")]
    if let Some(scale) = web::pixel_ratio() {
        return scale as f32;
    }
    window.scale_factor() as f32
}
#[cfg(not(target_arch = "wasm32"))]
fn pack_pixels(source: &PixelBuffer, destination: &mut [u32], width: usize) {
    // Integer logical viewports can require a raster one pixel larger than a
    // native window at fractional/retina scales. Crop rows, never flatten strides.
    for (target_row, source_row) in destination
        .chunks_exact_mut(width)
        .zip(source.pixels().chunks_exact(source.stride()))
    {
        for (target, pixel) in target_row.iter_mut().zip(source_row.chunks_exact(4)) {
            let (r, g, b) = match source.format() {
                PixelFormat::Bgra8888 => (pixel[2], pixel[1], pixel[0]),
                PixelFormat::Rgba8888 => (pixel[0], pixel[1], pixel[2]),
            };
            *target = u32::from_be_bytes([0, r, g, b]);
        }
    }
}
fn demo_fonts() -> Vec<FontResource> {
    let _span = telemetry::phase_span!("flow.reader.font_resources");
    // Reuse licensed repository fixtures rather than discovering system fonts.
    [
        include_bytes!("../../../crates/flow_document/tests/fixtures/fonts/literata.ttf")
            .as_slice(),
        include_bytes!("../../../crates/flow_document/tests/fixtures/fonts/literata-bold.ttf")
            .as_slice(),
        include_bytes!("../../../crates/flow_document/tests/fixtures/fonts/literata-italic.ttf")
            .as_slice(),
        include_bytes!(
            "../../../crates/flow_document/tests/fixtures/fonts/literata-bold-italic.ttf"
        )
        .as_slice(),
        include_bytes!("../../../crates/flow_document/tests/fixtures/fonts/fira-code.ttf")
            .as_slice(),
    ]
    .into_iter()
    .map(|bytes| FontResource::from_bytes(Arc::from(bytes)))
    .collect()
}
