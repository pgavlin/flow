//! Minimal portable demo chrome. No image bytes, decoding, or image caches.
use anyhow::Result;
use flow_publication::{
    document::{
        layout::{FontFamily, FontWeight, TextStyle},
        pixels::PaintTarget,
        text::FontSystem,
        viewer::*,
    },
    reading_session::{ReadingSession, ReadingSessionError, SessionEffect},
};
use std::{
    ops::{Deref, DerefMut},
    time::Duration,
};
/// Normalized keyboard input for demo-owned presentation.
#[derive(Clone, Copy, Debug)]
pub enum OverlayKey {
    Escape,
    Tab { reverse: bool },
    Activate,
    Left,
    Right,
    Up,
    Down,
    ZoomIn,
    ZoomOut,
    Reset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanAxis {
    Horizontal,
    Vertical,
}
#[derive(Clone, Copy, Debug)]
pub struct PointerButtonInput {
    pub pressed: bool,
    pub click_count: u8,
    pub extend_selection: bool,
}
pub type PresentationStamp = (Option<DocumentViewId>, Option<MediaViewId>, bool);
struct ChromeText {
    fonts: FontSystem,
}
impl ChromeText {
    fn new(
        settings: &flow_publication::document::settings::RenderSettings,
        resources: &[FontResource],
    ) -> Self {
        let raster = settings.rasterization();
        let mut fonts = FontSystem::new(
            &settings.body_fonts,
            &settings.code_fonts,
            raster.regular_gamma,
            raster.emphasized_gamma,
            raster.hinting,
            raster.positioning,
        );
        let options = flow_publication::document::font_context::FontContextOptions::default();
        fonts.set_cache_budget(options.cache_bytes);
        fonts.set_plan_capacity(options.plans_per_face);
        fonts.set_author_fonts(settings.author_fonts);
        for resource in resources {
            fonts.register_font(resource.clone());
        }
        Self { fonts }
    }
    fn paint_text_label<T: PaintTarget>(
        &mut self,
        target: &mut T,
        label: &str,
        position: (f32, f32),
        scale: f32,
        color: [u8; 3],
        size: f32,
    ) {
        let style = TextStyle {
            family: FontFamily::Proportional,
            size,
            weight: FontWeight::Normal,
            italic: false,
            strikethrough: false,
            link: false,
            initial_letter: None,
            baseline_shift: 0.0,
            letter_spacing: 0.0,
            bidi: Default::default(),
            bidi_boundary: None,
            shape_direction: flow_publication::document::model::flow::BaseDirection::Auto,
        };
        self.fonts
            .draw(target, label, &style, position, scale, color);
    }
}
pub struct DemoSession {
    inner: ReadingSession,
    labels: ChromeText,
    view: Option<MediaViewId>,
    menu: Option<ContextTarget>,
    focus: usize,
    size: (u32, u32),
    pointer: Option<(f32, f32)>,
    press: Option<((f32, f32), bool)>,
    tap: Option<(Duration, (f32, f32))>,
    capture: Option<(InteractionId, (f32, f32), bool)>,
    selection_tick: Option<Duration>,
    pan: Option<((f32, f32), (f32, f32))>,
    pan_capture: Option<InteractionId>,
    axis: Option<PanAxis>,
    epoch: Option<DocumentViewId>,
}
impl Deref for DemoSession {
    type Target = ReadingSession;
    fn deref(&self) -> &ReadingSession {
        &self.inner
    }
}
impl DerefMut for DemoSession {
    fn deref_mut(&mut self) -> &mut ReadingSession {
        &mut self.inner
    }
}
impl DemoSession {
    pub fn new(inner: ReadingSession, fonts: &[FontResource]) -> Self {
        let labels = ChromeText::new(&inner.settings().rendering, fonts);
        Self {
            inner,
            labels,
            view: None,
            menu: None,
            focus: 0,
            size: (1, 1),
            pointer: None,
            press: None,
            tap: None,
            capture: None,
            selection_tick: None,
            pan: None,
            pan_capture: None,
            axis: None,
            epoch: None,
        }
    }
    pub fn presentation_stamp(&self) -> PresentationStamp {
        (
            self.inner.viewer().document_view_id(),
            self.view,
            self.menu.is_some(),
        )
    }
    pub fn has_overlay(&self) -> bool {
        self.view.is_some() || self.menu.is_some()
    }
    fn viewport(&self, density: f32) -> MediaViewport {
        MediaViewport {
            width: self.size.0 as f32,
            height: (self.size.1 as f32 - 44.0).max(0.0),
            density,
        }
    }
    fn open(&mut self, target: MediaTarget) {
        self.cancel_pending_interaction();
        let viewport = self.viewport(1.0);
        if let Ok(id) = self.inner.open_media_view(target, viewport) {
            self.view = Some(id);
            self.menu = None;
            self.focus = 0;
            self.inner.request_redraw();
        }
    }
    pub fn take_effects(&mut self) -> Result<Vec<SessionEffect>, ReadingSessionError> {
        let mut redraw = false;
        let epoch = self.inner.viewer().document_view_id();
        if epoch != self.epoch {
            self.epoch = epoch;
            redraw |= self.menu.is_some();
            self.menu = None;
            self.capture = None;
            self.pan_capture = None;
            self.pan = None;
            self.axis = None;
            self.press = None;
            self.tap = None;
        }
        if self
            .view
            .is_some_and(|id| self.inner.media_view(id).is_none())
        {
            self.view = None;
            redraw = true;
        }
        let effects = self.inner.take_effects()?;
        let mut result = Vec::new();
        for effect in effects {
            match effect {
                SessionEffect::Viewer(ViewerEffect::InspectMedia { target, .. }) => {
                    self.open(target);
                    redraw = true;
                }
                SessionEffect::Viewer(ViewerEffect::ContextAvailable(target)) => {
                    self.cancel_pending_interaction();
                    self.menu = Some(target);
                    self.focus = 0;
                    redraw = true;
                }
                SessionEffect::Viewer(ViewerEffect::MediaViewClosed { id, .. })
                    if self.view == Some(id) =>
                {
                    self.view = None;
                    redraw = true;
                }
                SessionEffect::Viewer(ViewerEffect::MediaViewChanged(_)) => {
                    redraw = true;
                }
                SessionEffect::Viewer(ViewerEffect::InputReleased { interaction, .. }) => {
                    if self.capture.is_some_and(|c| c.0 == interaction) {
                        self.capture = None;
                    }
                    if self.pan_capture == Some(interaction) {
                        self.pan_capture = None;
                    }
                }
                other => result.push(other),
            }
        }
        if redraw
            && !result
                .iter()
                .any(|e| matches!(e, SessionEffect::Viewer(ViewerEffect::Redraw)))
        {
            result.push(SessionEffect::Viewer(ViewerEffect::Redraw));
        }
        Ok(result)
    }
    pub fn cancel_pending_interaction(&mut self) {
        self.selection_tick = None;
        self.inner.cancel_inputs(CancelReason::PresentationChanged);
        self.capture = None;
        self.pan_capture = None;
        self.pan = None;
        self.press = None;
        self.tap = None;
    }
    pub fn cancel_media_tap(&mut self) {
        self.tap = None;
        self.press = None;
    }
    pub fn dismiss_media(&mut self) -> bool {
        let had = self.has_overlay();
        self.cancel_pending_interaction();
        self.menu = None;
        if let Some(id) = self.view.take() {
            let _ = self.inner.close_media_view(id);
        }
        self.inner.request_redraw();
        had
    }
    fn menu_position(&self) -> (f32, f32) {
        let p = self
            .menu
            .as_ref()
            .and_then(|m| m.origin.point)
            .unwrap_or((16.0, 48.0));
        (
            p.0.clamp(0.0, (self.size.0 as f32 - 200.0).max(0.0)),
            p.1.clamp(0.0, (self.size.1 as f32 - 80.0).max(0.0)),
        )
    }
    pub fn context_menu(&mut self, point: Option<(f32, f32)>) -> bool {
        self.cancel_pending_interaction();
        if self.view.is_some() {
            return true;
        }
        if let Some(epoch) = self.inner.viewer().document_view_id() {
            return self
                .inner
                .document_command(epoch, DocumentCommand::DescribeContext(point))
                != InputOutcome::Unhandled;
        }
        false
    }
    pub fn primary_tap_at(&mut self, p: (f32, f32), now: Duration) -> bool {
        if let Some(menu) = self.menu.take() {
            let pos = menu.origin.point.unwrap_or((16.0, 48.0));
            let pos = (
                pos.0.clamp(0.0, (self.size.0 as f32 - 200.0).max(0.0)),
                pos.1.clamp(0.0, (self.size.1 as f32 - 80.0).max(0.0)),
            );
            if p.0 >= pos.0 && p.0 < pos.0 + 200.0 && p.1 >= pos.1 {
                let row = ((p.1 - pos.1) / 40.0) as usize;
                if row == 0
                    && let Some(media) = menu.media.clone()
                {
                    self.open(media);
                } else if row == usize::from(menu.media.is_some())
                    && let (Some(action), Some(epoch)) =
                        (menu.action, self.inner.viewer().document_view_id())
                {
                    self.inner
                        .document_command(epoch, DocumentCommand::ActivateTarget(action));
                }
            }
            self.inner.request_redraw();
            return true;
        }
        if let Some(id) = self.view {
            if p.1 < 44.0 {
                self.tap = None;
                self.control(((p.0 / (self.size.0 as f32 / 4.0).max(1.0)) as usize).min(3));
            } else {
                let local = (p.0, p.1 - 44.0);
                let inside = self
                    .inner
                    .media_view(id)
                    .and_then(|v| v.image_rect)
                    .is_some_and(|(x, y, w, h)| {
                        local.0 >= x && local.0 < x + w && local.1 >= y && local.1 < y + h
                    });
                if !inside {
                    self.tap = None;
                    return true;
                }
                let double = self.tap.take().is_some_and(|(t, q)| {
                    now.checked_sub(t)
                        .is_some_and(|d| d <= Duration::from_millis(350))
                        && (p.0 - q.0).hypot(p.1 - q.1) <= 24.0
                });
                if double {
                    self.double_click(p);
                } else {
                    self.tap = Some((now, p));
                }
            }
            return true;
        }
        if let Some(epoch) = self.inner.viewer().document_view_id() {
            self.inner
                .document_command(epoch, DocumentCommand::Activate(Some(p)))
                != InputOutcome::Unhandled
        } else {
            false
        }
    }
    fn double_click(&mut self, p: (f32, f32)) {
        self.tap = None;
        if let Some(id) = self.view
            && let Some(s) = self.inner.media_view(id)
            && let Some((x, y, w, h)) = s.image_rect
        {
            let p = (p.0, p.1 - 44.0);
            if p.0 >= x && p.0 < x + w && p.1 >= y && p.1 < y + h {
                let cmd = if s.zoom > 1.0 {
                    MediaCommand::Fit
                } else {
                    MediaCommand::ZoomBy {
                        factor: 2.0,
                        focal: p,
                    }
                };
                let _ = self.inner.media_command(id, cmd);
                self.inner.request_redraw();
            }
        }
    }
    pub fn pan_media(&mut self, delta: (f32, f32)) -> bool {
        self.tap = None;
        if let Some(id) = self.view {
            let _ = self.inner.media_command(id, MediaCommand::PanBy(delta));
            self.inner.request_redraw();
            true
        } else {
            self.menu.is_some()
        }
    }
    pub fn zoom_media(&mut self, factor: f32, focal: (f32, f32)) -> bool {
        self.tap = None;
        if self.has_overlay()
            && (focal.1 < 44.0 || self.pan.is_some_and(|(origin, _)| origin.1 < 44.0))
        {
            return true;
        }
        if let Some(id) = self.view {
            let _ = self.inner.media_command(
                id,
                MediaCommand::ZoomBy {
                    factor,
                    focal: (focal.0, focal.1 - 44.0),
                },
            );
            self.inner.request_redraw();
            true
        } else {
            self.menu.is_some()
        }
    }
    fn control(&mut self, index: usize) {
        let center = (self.size.0 as f32 / 2.0, (self.size.1 as f32 + 44.0) / 2.0);
        match index {
            0 => {
                self.dismiss_media();
            }
            1 => {
                self.zoom_media(1.5, center);
            }
            2 => {
                self.zoom_media(1.0 / 1.5, center);
            }
            _ => {
                if let Some(id) = self.view {
                    let _ = self.inner.media_command(id, MediaCommand::Fit);
                    self.inner.request_redraw();
                }
            }
        }
    }
    pub fn overlay_key(&mut self, key: OverlayKey) -> bool {
        if !self.has_overlay() {
            return false;
        }
        if self.menu.is_some() {
            match key {
                OverlayKey::Escape => {
                    self.menu = None;
                }
                OverlayKey::Tab { .. } | OverlayKey::Up | OverlayKey::Down => {
                    let count = self.menu.as_ref().map_or(1, |m| {
                        usize::from(m.media.is_some()) + usize::from(m.action.is_some())
                    });
                    self.focus = (self.focus + 1) % count.max(1);
                }
                OverlayKey::Activate => {
                    let p = self.menu_position();
                    self.primary_tap_at(
                        (p.0 + 10.0, p.1 + 20.0 + self.focus as f32 * 40.0),
                        Duration::ZERO,
                    );
                }
                _ => (),
            }
        } else {
            match key {
                OverlayKey::Escape => {
                    self.dismiss_media();
                }
                OverlayKey::Tab { reverse } => {
                    self.focus = (self.focus + if reverse { 3 } else { 1 }) % 4
                }
                OverlayKey::Activate => self.control(self.focus),
                OverlayKey::ZoomIn => self.control(1),
                OverlayKey::ZoomOut => self.control(2),
                OverlayKey::Reset => self.control(3),
                OverlayKey::Left => {
                    self.pan_media((40.0, 0.0));
                }
                OverlayKey::Right => {
                    self.pan_media((-40.0, 0.0));
                }
                OverlayKey::Up => {
                    self.pan_media((0.0, 40.0));
                }
                OverlayKey::Down => {
                    self.pan_media((0.0, -40.0));
                }
            }
        }
        self.inner.request_redraw();
        true
    }
    /// The host advances a held selection even when the pointer is stationary.
    pub fn advance_selection(&mut self, now: Duration) {
        if let Some((id, _, true)) = self.capture {
            if self.selection_tick.is_none_or(|deadline| now >= deadline) {
                self.inner.advance_input(id, now);
                self.selection_tick = Some(now + Duration::from_millis(16));
            }
        } else {
            self.selection_tick = None;
        }
    }
    pub fn selection_deadline(&self, now: Duration) -> Option<Duration> {
        self.capture
            .filter(|c| c.2)
            .map(|_| self.selection_tick.unwrap_or(now))
    }
    pub fn pointer_moved(&mut self, p: Option<(f32, f32)>) {
        let old = self.pointer;
        self.pointer = p;
        if self.has_overlay() {
            if let (Some((start, dragged)), Some(p)) = (&mut self.press, p) {
                if (p.0 - start.0).hypot(p.1 - start.1) >= 5.0 {
                    *dragged = true;
                    self.tap = None;
                }
                let pan = *dragged && start.1 >= 44.0;
                if pan && let Some(old) = old {
                    self.pan_media((p.0 - old.0, p.1 - old.1));
                }
            }
            if p.is_none() {
                self.tap = None;
            }
            return;
        }
        if let Some((id, start, mut dragged)) = self.capture {
            if let Some(p) = p {
                if !dragged && (p.0 - start.0).hypot(p.1 - start.1) >= 5.0 {
                    dragged = true;
                    self.inner
                        .update_input(id, DocumentInputUpdate::DragStarted(p));
                }
                self.inner
                    .update_input(id, DocumentInputUpdate::Position(p));
                self.capture = Some((id, start, dragged));
            }
        } else if let Some(view) = self.inner.viewer().document_view_id() {
            self.inner.hover_at(view, p);
        }
    }
    pub fn pointer_button(&mut self, input: PointerButtonInput, now: Duration) {
        let Some(p) = self.pointer else {
            if !input.pressed {
                if let Some((id, ..)) = self.capture.take() {
                    self.inner.cancel_input(id, CancelReason::CaptureLost);
                }
                self.press = None;
            }
            return;
        };
        if self.has_overlay() {
            if input.pressed {
                self.press = Some((p, false));
            } else if let Some((_, dragged)) = self.press.take()
                && !dragged
            {
                if self.view.is_some() && p.1 >= 44.0 {
                    self.tap = None;
                    if input.click_count == 2 {
                        self.double_click(p);
                    }
                } else {
                    self.primary_tap_at(p, now);
                }
            }
            return;
        }
        if input.pressed {
            if let Some(view) = self.inner.viewer().document_view_id() {
                let start = DocumentInputStart::Primary {
                    at: p,
                    selection: SelectionIntent {
                        unit: match input.click_count {
                            0 | 1 => SelectionUnit::Character,
                            2 => SelectionUnit::Word,
                            _ => SelectionUnit::Block,
                        },
                        extend: input.extend_selection,
                    },
                };
                if let InputOutcome::Capture { interaction, .. } =
                    self.inner.begin_input(view, PointerId(0), start)
                {
                    self.capture = Some((interaction, p, false));
                }
            }
        } else if let Some((id, ..)) = self.capture.take() {
            self.inner.end_input(id, p);
        }
    }
    pub fn wheel_horizontal(&mut self, delta: f32) -> bool {
        if self.has_overlay() {
            return true;
        }
        if let (Some(view), Some(at)) = (self.inner.viewer().document_view_id(), self.pointer) {
            self.inner.document_command(
                view,
                DocumentCommand::ScrollAt {
                    at,
                    axis: Axis::Horizontal,
                    delta: (delta, 0.0),
                },
            ) != InputOutcome::Unhandled
        } else {
            false
        }
    }
    pub fn begin_pan(&mut self, x: f32, y: f32) {
        self.pan = Some(((x, y), (x, y)));
        self.axis = None;
    }
    pub fn pan_axis(&self) -> Option<PanAxis> {
        self.axis
    }
    pub fn pan_to(&mut self, x: f32, y: f32) -> bool {
        #[cfg(target_arch = "wasm32")]
        let native_vertical = crate::web::native_scroll_active();
        #[cfg(not(target_arch = "wasm32"))]
        let native_vertical = false;
        self.pan_to_with_scroll_policy(x, y, native_vertical)
    }
    fn pan_to_with_scroll_policy(&mut self, x: f32, y: f32, native_vertical: bool) -> bool {
        let Some((origin, previous)) = self.pan else {
            return false;
        };
        self.pan = Some((origin, (x, y)));
        if self.has_overlay() {
            if origin.1 >= 44.0 {
                self.pan_media((x - previous.0, y - previous.1));
            }
            return true;
        }
        if self.axis.is_none() && (x - origin.0).hypot(y - origin.1) >= 5.0 {
            self.axis = Some(if (x - origin.0).abs() > (y - origin.1).abs() {
                PanAxis::Horizontal
            } else {
                PanAxis::Vertical
            });
            if (!native_vertical || self.axis != Some(PanAxis::Vertical))
                && let Some(view) = self.inner.viewer().document_view_id()
            {
                let axis = if self.axis == Some(PanAxis::Horizontal) {
                    Axis::Horizontal
                } else {
                    Axis::Vertical
                };
                if let InputOutcome::Capture { interaction, .. } = self.inner.begin_input(
                    view,
                    PointerId(1),
                    DocumentInputStart::Pan { at: origin, axis },
                ) {
                    self.pan_capture = Some(interaction);
                }
            }
        }
        if native_vertical && self.axis == Some(PanAxis::Vertical) {
            return true;
        }
        if let Some(id) = self.pan_capture {
            self.inner
                .update_input(id, DocumentInputUpdate::Position((x, y)));
            true
        } else {
            false
        }
    }
    pub fn end_pan(&mut self) {
        if let Some(id) = self.pan_capture.take()
            && let Some((_, p)) = self.pan
        {
            self.inner.end_input(id, p);
        }
        self.pan = None;
    }
    #[cfg(target_arch = "wasm32")]
    pub fn prepare_strip_scene(&mut self, width: u32, height: u32) -> bool {
        if self.size != (width, height) {
            self.cancel_pending_interaction();
        }
        self.size = (width, height);
        self.inner.prepare_continuous_scene(width, height)
    }

    pub fn render_into<T: PaintTarget>(
        &mut self,
        target: &mut T,
        width: u32,
        height: u32,
        scale: f32,
    ) -> Result<()> {
        if self.size != (width, height) {
            self.cancel_pending_interaction();
        }
        self.size = (width, height);
        let dark = self.inner.settings().dark_mode;
        let bg = if dark { [24; 3] } else { [245; 3] };
        let fg = if dark { [240; 3] } else { [24; 3] };
        if let Some(id) = self.view {
            if self.inner.media_view(id).is_none() {
                self.view = None;
                return self.inner.render_into(target, width, height, scale);
            }
            self.inner.set_media_viewport(id, self.viewport(scale))?;
            self.inner.prepare_media_view(id)?;
            target.clear(bg);
            let height = ((height as f32 - 44.0).max(0.0) * scale).ceil() as u32;
            let state =
                target.push_viewport((0, (44.0 * scale).round() as i32), target.width(), height);
            let painted = self.inner.paint_media_content(id, target);
            target.pop_viewport(state);
            painted?;
            if let Some(snapshot) = self.inner.media_view(id)
                && snapshot.raster_size.is_none()
            {
                let label = if snapshot.state == MediaLoadState::Failed {
                    "Image unavailable"
                } else {
                    "Loading image…"
                };
                self.labels
                    .paint_text_label(target, label, (16.0, 80.0), scale, fg, 14.0);
            }
            let cell = width as f32 / 4.0;
            for (i, label) in ["Close", "+", "−", "Fit"].iter().enumerate() {
                target.fill_rect(i as f32 * cell * scale, 0.0, cell * scale, 44.0 * scale, bg);
                self.labels.paint_text_label(
                    target,
                    label,
                    (i as f32 * cell + 12.0, 28.0),
                    scale,
                    fg,
                    14.0,
                );
                if i == self.focus {
                    target.fill_rect(
                        i as f32 * cell * scale,
                        41.0 * scale,
                        cell * scale,
                        2.0 * scale,
                        fg,
                    );
                }
            }
        } else {
            self.inner.render_into(target, width, height, scale)?;
        }
        if let Some(menu) = &self.menu {
            let p = self.menu_position();
            let actions = [
                menu.media.as_ref().map(|_| "Expand image"),
                menu.action.as_ref().map(|_| "Open link"),
            ];
            for (i, label) in actions.into_iter().flatten().enumerate() {
                {
                    let y = p.1 + i as f32 * 40.0;
                    target.fill_rect(p.0 * scale, y * scale, 200.0 * scale, 40.0 * scale, bg);
                    self.labels.paint_text_label(
                        target,
                        label,
                        (p.0 + 12.0, y + 26.0),
                        scale,
                        fg,
                        14.0,
                    );
                    if self.focus == i {
                        target.fill_rect(p.0 * scale, y * scale, 3.0 * scale, 40.0 * scale, fg);
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "presentation_tests.rs"]
mod tests;
