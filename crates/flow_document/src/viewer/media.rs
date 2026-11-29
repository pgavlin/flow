//! Modal media behavior. Hosts never hit-test viewer-owned chrome.
use super::*;
use crate::{
    layout::AtomicLayoutKind,
    lightbox::{MediaMenu, OverlayKey},
    pagination::PageFragment,
};

impl DocumentViewer {
    pub fn has_overlay(&self) -> bool {
        self.lightbox.is_some() || self.media_menu.is_some()
    }

    pub(super) fn image_node_at(&self, x: f32, y: f32) -> Option<flow::NodeId> {
        if self.overflow_pointer_is_clipped(x, y) {
            return None;
        }
        if self.reading_mode == ReadingMode::Continuous {
            let (x, y) = self.document_coordinates(x, y)?;
            let object = self.layout.atomic_at(x, y)?;
            return matches!(object.kind, AtomicLayoutKind::Image { .. })
                .then_some(object.node)
                .flatten();
        }
        let page = self.pages.pages.get(self.current_page)?;
        let margin = self.renderer.settings().theme.page_margin;
        let x = x - self.layout_x + self.overflow_offset_at(x, y);
        let y = y - margin;
        for fragment in &self.pages.fragments[page.fragments.as_range()] {
            let (block, offset, atomic) = match fragment {
                PageFragment::Atomic(f)
                    if x >= f.x && x < f.x + f.width && y >= f.y && y < f.y + f.height =>
                {
                    (f.block, (f.x, f.y), Some(f.atomic))
                }
                PageFragment::Lines(f) if y >= f.y && y < f.y + f.height => {
                    let first = self
                        .composed
                        .blocks
                        .get(f.block)?
                        .layout
                        .lines
                        .get(f.line_start)?;
                    (f.block, (0.0, f.y - first.y), None)
                }
                _ => continue,
            };
            let objects = &self.composed.blocks.get(block)?.layout.atomic_objects;
            for (i, object) in objects.iter().enumerate() {
                let hit = if let Some(index) = atomic {
                    i == index
                } else {
                    x >= object.x + offset.0
                        && x < object.x + offset.0 + object.width
                        && y >= object.y + offset.1
                        && y < object.y + offset.1 + object.height
                };
                if hit && matches!(object.kind, AtomicLayoutKind::Image { .. }) {
                    return object.node;
                }
            }
        }
        None
    }

    pub(super) fn media_for_node(&self, node: flow::NodeId) -> Option<(ImageRequest, (f32, f32))> {
        let document = self.document.as_ref()?;
        let flow::NodeKind::Image(image) = &document.get_node(node)?.kind else {
            return None;
        };
        let resource = document.get_resource(image.resource)?;
        let request = self
            .renderer
            .media_request(&resource.identity, document.resource_base());
        let pixels = self.renderer.media_pixels(&request);
        let dimensions = image
            .intrinsic_size
            .map(|s| (s.width.get(), s.height.get()))
            .or_else(|| self.renderer.media_dimensions(&request))
            .or_else(|| pixels.map(|p| (p.width() as f32, p.height() as f32)))?;
        Some((request, dimensions))
    }

    /// A context-menu gesture, at a viewport point or at current keyboard focus.
    pub fn context_menu(&mut self, point: Option<(f32, f32)>) -> bool {
        if self.lightbox.is_some() {
            return true;
        }
        let node = point
            .and_then(|(x, y)| self.image_node_at(x, y))
            .or_else(|| {
                if point.is_some() {
                    return None;
                }
                let target = self
                    .focused
                    .as_ref()
                    .and_then(|id| self.navigation.target(id))?;
                let document = self.document.as_ref()?;
                document
                    .nodes()
                    .find(|(id, n)| {
                        matches!(n.kind, flow::NodeKind::Image(_))
                            && (target.flow_node() == Some(*id) || target.flow_owns_node(Some(*id)))
                    })
                    .map(|(id, _)| id)
            });
        let Some((resource, intrinsic)) = node.and_then(|node| self.media_for_node(node)) else {
            return false;
        };
        let destination = if let Some((x, y)) = point {
            self.navigation_target_at_pointer(x, y)
                .and_then(|t| t.flow_destination())
                .cloned()
        } else {
            self.focused
                .as_ref()
                .and_then(|id| self.navigation.target(id))
                .and_then(|t| t.flow_destination())
                .cloned()
        };
        self.cancel_pending_interaction();
        let position = point.unwrap_or((16.0, 48.0));
        self.media_menu = Some(MediaMenu {
            resource,
            intrinsic,
            position: (
                position.0.clamp(0.0, (self.size.0 as f32 - 200.0).max(0.0)),
                position.1.clamp(0.0, (self.size.1 as f32 - 80.0).max(0.0)),
            ),
            destination,
            focus: 0,
        });
        self.request_redraw();
        true
    }

    pub fn primary_tap(&mut self, point: (f32, f32)) -> bool {
        if let Some(menu) = self.media_menu.take() {
            let (x, y) = menu.position;
            if point.0 >= x && point.0 < x + 200.0 && point.1 >= y && point.1 < y + 40.0 {
                self.open_media(menu.resource, menu.intrinsic);
            } else if point.0 >= x
                && point.0 < x + 200.0
                && point.1 >= y + 40.0
                && point.1 < y + 80.0
                && let Some(destination) = menu.destination
            {
                self.activate_destination(destination);
            }
            self.request_redraw();
            return true;
        }
        if self.lightbox.is_some() {
            if point.1 < 44.0 {
                let index = (point.0 / (self.size.0 as f32 / 4.0).max(1.0)) as usize;
                self.media_control(index.min(3));
            }
            return true;
        }
        if self
            .navigation_target_at_pointer(point.0, point.1)
            .is_some_and(|t| t.flow_destination().is_some())
        {
            return false;
        }
        let Some((request, intrinsic)) = self
            .image_node_at(point.0, point.1)
            .and_then(|id| self.media_for_node(id))
        else {
            return false;
        };
        self.open_media(request, intrinsic)
    }

    fn media_control(&mut self, control: usize) {
        let center = (self.size.0 as f32 * 0.5, self.size.1 as f32 * 0.5);
        match control {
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
                self.reset_media();
            }
        }
    }

    pub fn overlay_key(&mut self, key: OverlayKey) -> bool {
        if !self.has_overlay() {
            return false;
        }
        if let Some(menu) = &mut self.media_menu {
            match key {
                OverlayKey::Escape => {
                    self.media_menu = None;
                }
                OverlayKey::Tab { .. } | OverlayKey::Up | OverlayKey::Down => {
                    if menu.destination.is_some() {
                        menu.focus ^= 1;
                    }
                }
                OverlayKey::Activate => {
                    let p = (
                        menu.position.0 + 10.0,
                        menu.position.1 + 20.0 + menu.focus as f32 * 40.0,
                    );
                    self.primary_tap(p);
                }
                _ => {}
            }
        } else {
            match key {
                OverlayKey::Escape => {
                    self.dismiss_media();
                }
                OverlayKey::Tab { reverse } => {
                    let l = self.lightbox.as_mut().unwrap();
                    l.focus = (l.focus + if reverse { 3 } else { 1 }) % 4;
                }
                OverlayKey::Activate => self.media_control(self.lightbox.as_ref().unwrap().focus),
                OverlayKey::ZoomIn => self.media_control(1),
                OverlayKey::ZoomOut => self.media_control(2),
                OverlayKey::Reset => self.media_control(3),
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
        self.request_redraw();
        true
    }

    pub(super) fn paint_media<T: PaintTarget>(&mut self, surface: &mut T, scale: f32) {
        let bg = if self.dark_mode {
            [24, 24, 24]
        } else {
            [245, 245, 245]
        };
        let fg = if self.dark_mode {
            [240, 240, 240]
        } else {
            [24, 24, 24]
        };
        if let Some(lightbox) = &mut self.lightbox {
            if let Some(pixels) = self.renderer.media_pixels(&lightbox.resource)
                && lightbox.pixels.as_ref().is_none_or(|old| {
                    pixels.width() as u64 * pixels.height() as u64
                        >= old.width() as u64 * old.height() as u64
                })
            {
                lightbox.pixels = Some(pixels);
            }
            surface.clear(bg);
            if let Some(pixels) = &lightbox.pixels {
                let (x, y, w, h) = lightbox.transform.rect();
                // Fixed-size tiles bound scratch independently of zoom and viewport.
                for top in (0..surface.height()).step_by(256) {
                    for left in (0..surface.width()).step_by(256) {
                        let width = (surface.width() - left).min(256);
                        let height = (surface.height() - top).min(256);
                        let mut rgba = vec![0; width as usize * height as usize * 4];
                        for py in 0..height {
                            for px in 0..width {
                                let u = (((left + px) as f32 + 0.5) / scale - x) / w;
                                let v = (((top + py) as f32 + 0.5) / scale - y) / h;
                                if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                                    continue;
                                }
                                let sx = ((u * pixels.width() as f32) as usize)
                                    .min(pixels.width() as usize - 1);
                                let sy = ((v * pixels.height() as f32) as usize)
                                    .min(pixels.height() as usize - 1);
                                let source = &pixels.pixels()[sy * pixels.stride() + sx * 4..][..4];
                                let target = &mut rgba
                                    [(py as usize * width as usize + px as usize) * 4..][..4];
                                target.copy_from_slice(source);
                                if pixels.format() == crate::pixels::PixelFormat::Bgra8888 {
                                    target.swap(0, 2);
                                }
                            }
                        }
                        surface.blend_rgba(left as i32, top as i32, width, height, &rgba);
                    }
                }
            } else {
                self.renderer
                    .overlay_label(surface, "Loading image…", (16.0, 80.0), scale, fg);
            }
            let cell = self.size.0 as f32 / 4.0;
            for (i, label) in ["Close", "+", "−", "Fit"].iter().enumerate() {
                surface.fill_rect(i as f32 * cell * scale, 0.0, cell * scale, 44.0 * scale, bg);
                self.renderer.overlay_label(
                    surface,
                    label,
                    (i as f32 * cell + 12.0, 28.0),
                    scale,
                    fg,
                );
                if i == lightbox.focus {
                    surface.fill_rect(
                        i as f32 * cell * scale,
                        41.0 * scale,
                        cell * scale,
                        2.0 * scale,
                        fg,
                    );
                }
            }
        }
        if let Some(menu) = &self.media_menu {
            for (i, label) in [
                Some("Expand image"),
                menu.destination.as_ref().map(|_| "Open link"),
            ]
            .into_iter()
            .enumerate()
            {
                if let Some(label) = label {
                    let (x, y) = (menu.position.0, menu.position.1 + i as f32 * 40.0);
                    surface.fill_rect(x * scale, y * scale, 200.0 * scale, 40.0 * scale, bg);
                    self.renderer
                        .overlay_label(surface, label, (x + 12.0, y + 26.0), scale, fg);
                    if menu.focus == i {
                        surface.fill_rect(x * scale, y * scale, 3.0 * scale, 40.0 * scale, fg);
                    }
                }
            }
        }
    }
}
