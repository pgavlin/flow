//! Chrome-free media views sharing the document's resource and font owner.
//!
//! Open an engine-issued [`MediaTarget`], declare its local [`MediaViewport`], apply
//! [`MediaCommand`]s, prepare, and composite content into a clipped paint target.
//! Creating a view does not change document focus or intercept document input:
//! hosts own menus, backdrop, labels, chrome, key bindings, and modal routing.
//!
//! Multiple views share registered fonts, generated-source bindings, image-cache
//! budgets, and acquisitions, but retain independent transforms. Pinned previews
//! stay charged through cache trimming. Failed upgrades preserve usable previews;
//! incompatible source/font/policy changes require preparation before painting.
//! No second SVG cache, implicit system fonts, or resource I/O is introduced.
//!
//! Views can open before metadata is available. Transform commands without geometry
//! are no-ops, not gestures to replay later. Fit is minimum zoom; focal zoom/resize
//! preserve the relevant image point subject to clamping. Raster dimensions never
//! replace intrinsic dimensions.
//!
//! [`ViewerEffect::MediaViewChanged`] is coalesced per view until drained; snapshots
//! expose its latest state/revision without pixel ownership. Close releases that
//! view's pins/interests and cancels dedicated work only after its last interested
//! view closes. Document-owned metadata and separate document acquisitions remain
//! valid. Replacement/suspension/resource-scope changes close all views and invalidate
//! handles; views are not history state. Late replies cannot resurrect them.
//!
//! Older lightbox/overlay/key/tap APIs belong in host adapters. The demo's
//! `presentation.rs` implements the existing minimal controls using this API.
use super::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
pub(super) fn identity() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
/// Opaque current-document identity, invalidated by replacement/suspension/scope changes.
pub struct DocumentViewId(pub(super) u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
/// Opaque owner-qualified identity for one independently transformed media view.
pub struct MediaViewId(u64);
/// An engine-issued logical image binding, never an acquisition ticket or URL.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaTarget {
    pub(super) document: DocumentViewId,
    resource: flow::ResourceId,
    pub(super) node: flow::NodeId,
}
#[derive(Clone, Copy, Debug, PartialEq)]
/// Local logical content extent and physical pixels per logical unit, excluding chrome.
/// A zero axis suspends work/painting while preserving the last valid transform.
/// Invalid/non-finite geometry, density, or policy-exceeding extents are rejected.
pub struct MediaViewport {
    pub width: f32,
    pub height: f32,
    pub density: f32,
}
impl MediaViewport {
    fn valid(self, limit: f32) -> bool {
        self.width.is_finite()
            && self.height.is_finite()
            && self.width >= 0.0
            && self.height >= 0.0
            && self.density.is_finite()
            && self.density > 0.0
            && self.width <= limit
            && self.height <= limit
            && (self.suspended()
                || crate::render::render_surface_size(self.width, self.height, self.density)
                    .is_ok())
    }
    fn suspended(self) -> bool {
        self.width == 0.0 || self.height == 0.0
    }
}
#[derive(Clone, Copy, Debug)]
/// Configurable per-owner admission/transform policy. Zero `max_views` disables opening.
/// Unsafe floating-point combinations and limits below existing usage are rejected.
pub struct MediaViewOptions {
    pub max_views: usize,
    pub max_zoom: f32,
    pub max_viewport_axis: f32,
}
impl Default for MediaViewOptions {
    fn default() -> Self {
        Self {
            max_views: 4,
            max_zoom: crate::media_transform::MAX_ZOOM,
            max_viewport_axis: 1_000_000.0,
        }
    }
}
#[derive(Clone, Copy, Debug)]
/// Cheap local transform operations; hosts bind wheel, pinch, keys, and double taps.
/// Clamping/no geometry is a no-op, never permission to route input to the document.
pub enum MediaCommand {
    PanBy((f32, f32)),
    ZoomBy { factor: f32, focal: (f32, f32) },
    Fit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
/// Stale capability, invalid input, policy rejection, or missing preparation.
pub enum MediaViewError {
    #[error("stale media view or target")]
    Stale,
    #[error("invalid media viewport or command")]
    Invalid,
    #[error("media view policy limit")]
    Limit,
    #[error("media content needs preparation")]
    NotPrepared,
}
#[derive(Clone, Debug, PartialEq, Eq)]
/// Observable acquisition/preparation failure; may coexist with a valid preview.
pub enum MediaFailure {
    Acquisition { metadata: bool },
    Preparation(String),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Current prepared content availability. A failed upgrade can still be `Ready`.
pub enum MediaLoadState {
    Loading,
    Ready,
    Failed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Distinguishes ordinary dismissal from teardown, avoiding obsolete focus restoration.
pub enum MediaCloseReason {
    Closed,
    DocumentChanged,
}
#[derive(Clone, Debug)]
/// Read-only description, local geometry, loading/failure, and preparation state.
/// All transforms are logical; `raster_size` is physical and not intrinsic size.
/// No pixel backing is exposed. Hosts draw loading/error text and their own chrome.
pub struct MediaViewSnapshot {
    pub id: MediaViewId,
    pub viewport: MediaViewport,
    pub document: DocumentViewId,
    pub resource: flow::ResourceId,
    pub description: Arc<str>,
    pub revision: u64,
    pub state: MediaLoadState,
    pub failure: Option<MediaFailure>,
    pub intrinsic_size: Option<(f32, f32)>,
    pub image_rect: Option<(f32, f32, f32, f32)>,
    pub zoom: f32,
    pub pan: (f32, f32),
    pub max_zoom: f32,
    pub raster_size: Option<(u32, u32)>,
    pub suspended: bool,
    pub needs_preparation: bool,
}
struct MediaView {
    resource: flow::ResourceId,
    description: Arc<str>,
    request: ImageRequest,
    viewport: MediaViewport,
    transform: Option<crate::media_transform::MediaTransform>,
    pixels: Option<Arc<ImagePixels>>,
    generation: Option<u64>,
    requested_axis: u32,
    revision: u64,
    dirty: bool,
    failure: Option<MediaFailure>,
}
struct MediaLoad {
    request: ImageRequest,
    owners: BTreeSet<MediaViewId>,
}
pub(super) struct MediaViews {
    pub document: DocumentViewId,
    options: MediaViewOptions,
    views: BTreeMap<MediaViewId, MediaView>,
    loads: Vec<MediaLoad>,
}
impl Default for MediaViews {
    fn default() -> Self {
        Self {
            document: DocumentViewId(identity()),
            options: Default::default(),
            views: BTreeMap::new(),
            loads: Vec::new(),
        }
    }
}
fn signal(effects: &mut Vec<ViewerEffect>, id: MediaViewId) {
    if !effects
        .iter()
        .any(|e| matches!(e,ViewerEffect::MediaViewChanged(candidate) if *candidate==id))
    {
        effects.push(ViewerEffect::MediaViewChanged(id));
    }
}
impl DocumentViewer {
    /// Identify the current document for scoped input/targets; absent without a document.
    pub fn document_view_id(&self) -> Option<DocumentViewId> {
        self.document.as_ref().map(|_| self.media_views.document)
    }
    /// Resolve an image at a logical viewport point, or at keyboard focus for `None`.
    pub fn media_target_at(&self, point: Option<(f32, f32)>) -> Option<MediaTarget> {
        let node = if let Some((x, y)) = point {
            self.image_node_at(x, y)
        } else {
            self.focused
                .as_ref()
                .and_then(|id| self.navigation.target(id))
                .and_then(|t| {
                    self.document
                        .as_ref()?
                        .nodes()
                        .find(|(id, n)| {
                            matches!(n.kind, flow::NodeKind::Image(_))
                                && (t.flow_node() == Some(*id) || t.flow_owns_node(Some(*id)))
                        })
                        .map(|(id, _)| id)
                })
        }?;
        self.media_target(node)
    }
    /// Issue a target for an image node in this document, including before metadata loads.
    pub fn media_target(&self, node: flow::NodeId) -> Option<MediaTarget> {
        let flow::NodeKind::Image(image) = &self.document.as_ref()?.get_node(node)?.kind else {
            return None;
        };
        Some(MediaTarget {
            document: self.media_views.document,
            resource: image.resource,
            node,
        })
    }
    pub(super) fn media_description(&self, node: flow::NodeId) -> Arc<str> {
        self.document
            .as_ref()
            .and_then(|d| d.get_node(node))
            .and_then(|n| match &n.kind {
                flow::NodeKind::Image(i) => i.title.clone().or_else(|| match &i.alternative {
                    flow::ImageAlternative::Text(t) => Some(t.as_str().to_owned()),
                    _ => None,
                }),
                _ => None,
            })
            .unwrap_or_else(|| "Image".into())
            .into()
    }
    /// Configure count/zoom/extent policy without silently evicting live views.
    pub fn set_media_view_options(
        &mut self,
        options: MediaViewOptions,
    ) -> Result<(), MediaViewError> {
        if !options.max_zoom.is_finite()
            || options.max_zoom < 1.0
            || !options.max_viewport_axis.is_finite()
            || options.max_viewport_axis <= 0.0
            || options.max_viewport_axis as f64 * options.max_zoom as f64 > f32::MAX as f64
        {
            return Err(MediaViewError::Invalid);
        }
        if self.media_views.views.len() > options.max_views
            || self.media_views.views.values().any(|v| {
                v.viewport.width > options.max_viewport_axis
                    || v.viewport.height > options.max_viewport_axis
            })
        {
            return Err(MediaViewError::Limit);
        }
        self.media_views.options = options;
        for (id, v) in &mut self.media_views.views {
            if let Some(t) = &mut v.transform {
                t.set_max_zoom(options.max_zoom);
            }
            v.dirty = true;
            v.revision += 1;
            signal(&mut self.effects, *id);
        }
        Ok(())
    }
    /// Admit an independently transformed view of a scoped target, possibly still loading.
    /// Does not cancel document capture or install a modal; the presenting host decides.
    pub fn open_media_view(
        &mut self,
        target: MediaTarget,
        viewport: MediaViewport,
    ) -> Result<MediaViewId, MediaViewError> {
        if target.document != self.media_views.document {
            return Err(MediaViewError::Stale);
        }
        if !viewport.valid(self.media_views.options.max_viewport_axis) {
            return Err(MediaViewError::Invalid);
        }
        if self.media_views.views.len() >= self.media_views.options.max_views {
            return Err(MediaViewError::Limit);
        }
        let doc = self.document.as_ref().ok_or(MediaViewError::Stale)?;
        let resource = doc
            .get_resource(target.resource)
            .ok_or(MediaViewError::Stale)?;
        let description = doc
            .get_node(target.node)
            .and_then(|n| match &n.kind {
                flow::NodeKind::Image(i) => i.title.clone().or_else(|| match &i.alternative {
                    flow::ImageAlternative::Text(t) => Some(t.as_str().to_owned()),
                    _ => None,
                }),
                _ => None,
            })
            .unwrap_or_else(|| "Image".into());
        let request = self
            .renderer
            .media_request(&resource.identity, doc.resource_base());
        let id = MediaViewId(identity());
        self.media_views.views.insert(
            id,
            MediaView {
                resource: target.resource,
                description: description.into(),
                generation: self.renderer.media_source_generation(&request),
                pixels: self.renderer.media_pixels(&request),
                request,
                viewport,
                transform: None,
                requested_axis: 0,
                revision: 1,
                dirty: true,
                failure: None,
            },
        );
        signal(&mut self.effects, id);
        Ok(id)
    }
    /// Snapshot current state without preparing/rasterizing; `None` for closed/stale IDs.
    pub fn media_view(&self, id: MediaViewId) -> Option<MediaViewSnapshot> {
        let v = self.media_views.views.get(&id)?;
        Some(MediaViewSnapshot {
            id,
            viewport: v.viewport,
            document: self.media_views.document,
            resource: v.resource,
            description: v.description.clone(),
            revision: v.revision,
            state: if v.pixels.is_some() {
                MediaLoadState::Ready
            } else if v.failure.is_some() {
                MediaLoadState::Failed
            } else {
                MediaLoadState::Loading
            },
            failure: v.failure.clone(),
            intrinsic_size: v.transform.as_ref().map(|t| t.intrinsic()),
            image_rect: v.transform.as_ref().map(|t| t.rect()),
            zoom: v.transform.as_ref().map_or(1.0, |t| t.zoom()),
            pan: v.transform.as_ref().map_or((0.0, 0.0), |t| t.pan()),
            max_zoom: self.media_views.options.max_zoom,
            raster_size: v.pixels.as_ref().map(|p| (p.width(), p.height())),
            suspended: v.viewport.suspended(),
            needs_preparation: v.dirty,
        })
    }
    /// Set content extent/density; preserve zoom and the center image point on resize.
    pub fn set_media_viewport(
        &mut self,
        id: MediaViewId,
        viewport: MediaViewport,
    ) -> Result<(), MediaViewError> {
        if !viewport.valid(self.media_views.options.max_viewport_axis) {
            return Err(MediaViewError::Invalid);
        }
        let v = self
            .media_views
            .views
            .get_mut(&id)
            .ok_or(MediaViewError::Stale)?;
        if v.viewport != viewport {
            v.viewport = viewport;
            if !viewport.suspended()
                && let Some(t) = &mut v.transform
            {
                t.resize((viewport.width, viewport.height));
            }
            v.dirty = true;
            v.revision += 1;
            signal(&mut self.effects, id);
        }
        Ok(())
    }
    /// Update a transform cheaply and mark changed content for explicit preparation.
    pub fn media_command(
        &mut self,
        id: MediaViewId,
        command: MediaCommand,
    ) -> Result<(), MediaViewError> {
        match command {
            MediaCommand::PanBy((x, y)) if !x.is_finite() || !y.is_finite() => {
                return Err(MediaViewError::Invalid);
            }
            MediaCommand::ZoomBy {
                factor,
                focal: (x, y),
            } if !factor.is_finite() || factor <= 0.0 || !x.is_finite() || !y.is_finite() => {
                return Err(MediaViewError::Invalid);
            }
            _ => (),
        }
        let v = self
            .media_views
            .views
            .get_mut(&id)
            .ok_or(MediaViewError::Stale)?;
        if let Some(t) = &mut v.transform {
            let before = (t.rect(), t.zoom());
            match command {
                MediaCommand::PanBy(d) => t.pan_by(d),
                MediaCommand::ZoomBy { factor, focal } => t.zoom_by(factor, focal),
                MediaCommand::Fit => t.reset(),
            }
            if before != (t.rect(), t.zoom()) {
                v.dirty = true;
                v.revision += 1;
                signal(&mut self.effects, id);
            }
        }
        Ok(())
    }
    /// Resolve metadata, select shared bounded raster tiers, and schedule/accomplish work.
    /// Acquisition stays in normal viewer/session effects; painting does not schedule it.
    pub fn prepare_media_view(&mut self, id: MediaViewId) -> Result<(), MediaViewError> {
        self.media_views
            .loads
            .retain(|load| self.renderer.accepts_image_response(&load.request));
        let v = self
            .media_views
            .views
            .get_mut(&id)
            .ok_or(MediaViewError::Stale)?;
        if v.viewport.suspended() {
            v.dirty = false;
            return Ok(());
        }
        let before = (
            v.transform.as_ref().map(|t| t.rect()),
            v.pixels.as_ref().map(|p| p.resource_id()),
            v.failure.clone(),
        );
        let document = self.document.as_ref().ok_or(MediaViewError::Stale)?;
        let binding = document
            .get_resource(v.resource)
            .ok_or(MediaViewError::Stale)?;
        let request = self
            .renderer
            .media_request(&binding.identity, document.resource_base());
        if request.key() != v.request.key() {
            v.request = request;
            v.generation = None;
            v.pixels = None;
            v.requested_axis = 0;
        }
        let generation = self.renderer.media_source_generation(&v.request);
        if generation != v.generation {
            v.pixels = None;
            v.requested_axis = 0;
            v.generation = generation;
        }
        if let Some(size) = self.renderer.media_dimensions(&v.request) {
            if let Some(t) = &mut v.transform {
                t.set_intrinsic(size)
            } else {
                v.transform = crate::media_transform::MediaTransform::with_max_zoom(
                    size,
                    (v.viewport.width, v.viewport.height),
                    self.media_views.options.max_zoom,
                );
                if let Some(t) = &mut v.transform {
                    t.set_max_zoom(self.media_views.options.max_zoom);
                }
            }
        }
        if let Some(t) = &v.transform {
            let (_, _, w, h) = t.rect();
            let cap = self.renderer.settings().media_raster_max_axis.max(1);
            let axis = ((w.max(h) as f64 * v.viewport.density as f64)
                .ceil()
                .clamp(1.0, cap as f64) as u32)
                .checked_next_power_of_two()
                .unwrap_or(cap)
                .min(cap);
            if axis > v.requested_axis {
                v.requested_axis = axis;
                let ratio = axis as f64 / w.max(h) as f64;
                let mut r = v.request.clone();
                let width = (w as f64 * ratio).round().max(1.0) as u32;
                let height = (h as f64 * ratio).round().max(1.0) as u32;
                r.desired_width = Some(width);
                r.desired_height = Some(height);
                if !v
                    .pixels
                    .as_ref()
                    .is_some_and(|p| p.width() >= width && p.height() >= height)
                {
                    if let Some(load) = self.media_views.loads.iter_mut().find(|l| {
                        l.request.key() == r.key()
                            && l.request.desired_width.is_some_and(|w| w >= width)
                            && l.request.desired_height.is_some_and(|h| h >= height)
                    }) {
                        load.owners.insert(id);
                    } else if let Some(request) = self.renderer.media_upgrade(r) {
                        self.media_views.loads.push(MediaLoad {
                            request: request.clone(),
                            owners: BTreeSet::from([id]),
                        });
                        self.effects.push(ViewerEffect::RequestImagePixels(request));
                    }
                }
            }
        } else {
            self.renderer.ensure_media_metadata(&v.request);
        }
        if let Some(p) = self.renderer.media_pixels(&v.request)
            && v.pixels.as_ref().is_none_or(|old| {
                p.width() as u64 * p.height() as u64 >= old.width() as u64 * old.height() as u64
            })
        {
            v.pixels = Some(p);
        }
        v.failure = self.renderer.media_failure(&v.request);
        v.dirty = false;
        if before
            != (
                v.transform.as_ref().map(|t| t.rect()),
                v.pixels.as_ref().map(|p| p.resource_id()),
                v.failure.clone(),
            )
        {
            v.revision += 1;
            signal(&mut self.effects, id);
        }
        self.collect_image_requests();
        Ok(())
    }
    /// Composite prepared pixels only; never clear, draw labels/chrome, or schedule work.
    ///
    /// Translate/clip the target into the content rectangle. Its local visible bounds
    /// must fit the viewport's physical extent (`PaintTarget::visible_bounds` must
    /// reflect viewport stacks). Density is applied here, not a second time by the
    /// target. Dirty content returns `NotPrepared`; suspended content paints nothing.
    pub fn paint_media_content<T: PaintTarget>(
        &mut self,
        id: MediaViewId,
        target: &mut T,
    ) -> Result<(), MediaViewError> {
        let v = self
            .media_views
            .views
            .get(&id)
            .ok_or(MediaViewError::Stale)?;
        if v.viewport.suspended() {
            return Ok(());
        }
        if v.dirty {
            return Err(MediaViewError::NotPrepared);
        }
        let expected = crate::render::render_surface_size(
            v.viewport.width,
            v.viewport.height,
            v.viewport.density,
        )
        .map_err(|_| MediaViewError::Invalid)?;
        let bounds = target.visible_bounds();
        if bounds.2 as i64 > expected.0 as i64 || bounds.3 as i64 > expected.1 as i64 {
            return Err(MediaViewError::Invalid);
        }
        if let (Some(t), Some(p)) = (&v.transform, &v.pixels) {
            let (x, y, w, h) = t.rect();
            let s = v.viewport.density;
            crate::render::paint_image(
                target,
                p,
                ((x * s).round() as i32, (y * s).round() as i32),
                (
                    (w * s).round().max(0.0) as u32,
                    (h * s).round().max(0.0) as u32,
                ),
                &self.renderer.image_resource_context(),
            );
        }
        Ok(())
    }
    /// Release this view's pins/interests and emit `MediaViewClosed` exactly once.
    /// Shared/document work and useful cached resources survive; dedicated tickets do not.
    pub fn close_media_view(&mut self, id: MediaViewId) -> Result<(), MediaViewError> {
        self.close_media_view_reason(id, MediaCloseReason::Closed)
    }
    fn close_media_view_reason(
        &mut self,
        id: MediaViewId,
        reason: MediaCloseReason,
    ) -> Result<(), MediaViewError> {
        self.media_views
            .views
            .remove(&id)
            .ok_or(MediaViewError::Stale)?;
        self.media_views.loads.retain_mut(|load| {
            load.owners.remove(&id);
            if load.owners.is_empty() {
                self.renderer.cancel_media_request(&load.request);
                false
            } else {
                true
            }
        });
        self.effects
            .retain(|e| !matches!(e,ViewerEffect::MediaViewChanged(candidate) if *candidate==id));
        self.effects
            .push(ViewerEffect::MediaViewClosed { id, reason });
        Ok(())
    }
    pub(super) fn close_media_views(&mut self) {
        self.cancel_inputs(CancelReason::DocumentChanged);
        let ids: Vec<_> = self.media_views.views.keys().copied().collect();
        for id in ids {
            let _ = self.close_media_view_reason(id, MediaCloseReason::DocumentChanged);
        }
        self.media_views.document = DocumentViewId(identity());
    }
    pub(super) fn notify_media_resources(&mut self) {
        for (id, v) in &mut self.media_views.views {
            if !v.dirty {
                v.revision += 1;
            }
            v.dirty = true;
            signal(&mut self.effects, *id);
        }
    }
    pub(super) fn refresh_media_views(&mut self) {
        for (id, v) in &mut self.media_views.views {
            v.dirty = true;
            v.requested_axis = 0;
            signal(&mut self.effects, *id);
        }
    }
    pub(super) fn invalidate_media_views(&mut self) {
        for (id, v) in &mut self.media_views.views {
            if self.renderer.is_svg(&v.request) {
                v.pixels = None;
            }
            v.dirty = true;
            v.requested_axis = 0;
            signal(&mut self.effects, *id);
        }
    }
}
