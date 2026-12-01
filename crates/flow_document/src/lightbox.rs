//! Platform-independent media inspection geometry.
//!
//! Coordinates are logical viewport units, independent of decoded pixel density.
//! Transform changes never allocate image buffers or modify document layout.

use crate::viewer::ImageRequest;

/// Retained overlay state. Pixel upgrades do not change intrinsic geometry.
#[derive(Clone)]
pub struct MediaLightbox {
    pub(crate) resource: ImageRequest,
    pub(crate) transform: MediaTransform,
    pub(crate) pixels: Option<std::sync::Arc<crate::images::ImagePixels>>,
    pub(crate) focus: usize,
    /// Highest physical-resolution tier already requested during this inspection.
    pub(crate) requested_axis: u32,
    pub(crate) source_generation: Option<u64>,
}

impl MediaLightbox {
    /// Effective raster currently displayed, independent of intrinsic geometry.
    pub fn raster_size(&self) -> Option<(u32, u32)> {
        self.pixels.as_ref().map(|p| (p.width(), p.height()))
    }

    pub fn resource(&self) -> &ImageRequest {
        &self.resource
    }

    pub fn transform(&self) -> &MediaTransform {
        &self.transform
    }
}

/// Normalized keyboard input for transient viewer UI.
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

#[derive(Clone)]
pub(crate) struct MediaMenu {
    pub resource: ImageRequest,
    pub intrinsic: (f32, f32),
    pub position: (f32, f32),
    pub destination: Option<crate::model::flow::Destination>,
    pub focus: usize,
}

/// Maximum magnification relative to fit, independent of image decode budgets.
pub const MAX_ZOOM: f32 = 32.0;

/// Bounded transform for a media resource with stable intrinsic dimensions.
#[derive(Clone, Debug)]
pub struct MediaTransform {
    intrinsic: (f32, f32),
    viewport: (f32, f32),
    zoom: f32,
    pan: (f32, f32),
}

impl MediaTransform {
    /// Returns `None` for empty or non-finite intrinsic dimensions.
    pub fn new(intrinsic: (f32, f32), viewport: (f32, f32)) -> Option<Self> {
        if !positive(intrinsic.0) || !positive(intrinsic.1) {
            return None;
        }
        Some(Self {
            intrinsic,
            viewport: sanitize_viewport(viewport),
            zoom: 1.0,
            pan: (0.0, 0.0),
        })
    }

    pub(crate) fn set_intrinsic(&mut self, intrinsic: (f32, f32)) {
        if intrinsic == self.intrinsic || !positive(intrinsic.0) || !positive(intrinsic.1) {
            return;
        }
        let old = self.rect();
        self.intrinsic = intrinsic;
        let new = self.rect();
        self.pan.0 = if old.2 > 0.0 {
            (self.pan.0 as f64 * new.2 as f64 / old.2 as f64)
                .clamp(f32::MIN as f64, f32::MAX as f64) as f32
        } else {
            0.0
        };
        self.pan.1 = if old.3 > 0.0 {
            (self.pan.1 as f64 * new.3 as f64 / old.3 as f64)
                .clamp(f32::MIN as f64, f32::MAX as f64) as f32
        } else {
            0.0
        };
        self.clamp_pan();
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    pub fn pan(&self) -> (f32, f32) {
        self.pan
    }

    /// Logical units per intrinsic media unit.
    pub fn scale(&self) -> f32 {
        let fit = (self.viewport.0 as f64 / self.intrinsic.0 as f64)
            .min(self.viewport.1 as f64 / self.intrinsic.1 as f64);
        // Keep arithmetic finite even for pathological public API inputs.
        (fit * self.zoom as f64).clamp(f32::MIN_POSITIVE as f64, f32::MAX as f64) as f32
    }

    /// Viewport-space media rectangle `(x, y, width, height)`.
    pub fn rect(&self) -> (f32, f32, f32, f32) {
        let fit = (self.viewport.0 as f64 / self.intrinsic.0 as f64)
            .min(self.viewport.1 as f64 / self.intrinsic.1 as f64);
        let width = (self.intrinsic.0 as f64 * fit * self.zoom as f64) as f32;
        let height = (self.intrinsic.1 as f64 * fit * self.zoom as f64) as f32;
        (
            (self.viewport.0 - width) * 0.5 + self.pan.0,
            (self.viewport.1 - height) * 0.5 + self.pan.1,
            width,
            height,
        )
    }

    pub fn reset(&mut self) {
        self.zoom = 1.0;
        self.pan = (0.0, 0.0);
    }

    pub fn pan_by(&mut self, delta: (f32, f32)) {
        if !delta.0.is_finite() || !delta.1.is_finite() {
            return;
        }
        self.pan.0 =
            (self.pan.0 as f64 + delta.0 as f64).clamp(-(f32::MAX as f64), f32::MAX as f64) as f32;
        self.pan.1 =
            (self.pan.1 as f64 + delta.1 as f64).clamp(-(f32::MAX as f64), f32::MAX as f64) as f32;
        self.clamp_pan();
    }

    /// Magnify about a viewport-space focal point, subject to edge clamping.
    pub fn zoom_by(&mut self, factor: f32, focal: (f32, f32)) {
        if !positive(factor) || !focal.0.is_finite() || !focal.1.is_finite() {
            return;
        }
        let zoom = (self.zoom as f64 * factor as f64).clamp(1.0, MAX_ZOOM as f64) as f32;
        let ratio = zoom as f64 / self.zoom as f64;
        let axis = |point: f32, extent: f32, pan: f32| {
            let offset = point as f64 - extent as f64 * 0.5;
            (offset - (offset - pan as f64) * ratio).clamp(-(f32::MAX as f64), f32::MAX as f64)
                as f32
        };
        self.pan = (
            axis(focal.0, self.viewport.0, self.pan.0),
            axis(focal.1, self.viewport.1, self.pan.1),
        );
        self.zoom = zoom;
        self.clamp_pan();
    }

    /// Preserve relative-to-fit zoom and the image point at viewport center.
    pub fn resize(&mut self, viewport: (f32, f32)) {
        let old_fit = (self.viewport.0 as f64 / self.intrinsic.0 as f64)
            .min(self.viewport.1 as f64 / self.intrinsic.1 as f64);
        self.viewport = sanitize_viewport(viewport);
        let new_fit = (self.viewport.0 as f64 / self.intrinsic.0 as f64)
            .min(self.viewport.1 as f64 / self.intrinsic.1 as f64);
        let ratio = new_fit / old_fit;
        self.pan = (
            (self.pan.0 as f64 * ratio) as f32,
            (self.pan.1 as f64 * ratio) as f32,
        );
        self.clamp_pan();
    }

    fn clamp_pan(&mut self) {
        let (_, _, width, height) = self.rect();
        let x = ((width - self.viewport.0) * 0.5).max(0.0);
        let y = ((height - self.viewport.1) * 0.5).max(0.0);
        self.pan.0 = self.pan.0.clamp(-x, x);
        self.pan.1 = self.pan.1.clamp(-y, y);
    }
}

fn positive(value: f32) -> bool {
    value.is_finite() && value > 0.0
}

fn sanitize_viewport(size: (f32, f32)) -> (f32, f32) {
    // Real hosts use far smaller viewports. Limit dimensions so all geometry
    // remains finite, including magnification and zero-sized suspended windows.
    let axis = |value: f32| {
        if value.is_finite() {
            value.clamp(1.0, 1_000_000.0)
        } else {
            1.0
        }
    };
    (axis(size.0), axis(size.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transform() -> MediaTransform {
        MediaTransform::new((1000.0, 500.0), (800.0, 600.0)).unwrap()
    }

    #[test]
    fn fits_and_centers() {
        assert_eq!(transform().rect(), (0.0, 100.0, 800.0, 400.0));
    }

    #[test]
    fn focal_point_is_stable() {
        let mut t = transform();
        let focal = (300.0, 250.0);
        let before = t.rect();
        t.zoom_by(3.0, focal);
        let after = t.rect();
        assert!(((focal.0 - before.0) / before.2 - (focal.0 - after.0) / after.2).abs() < 1e-6);
        assert!(((focal.1 - before.1) / before.3 - (focal.1 - after.1) / after.3).abs() < 1e-6);
    }

    #[test]
    fn clamps_zoom_and_pan_and_resets() {
        let mut t = transform();
        t.pan_by((100.0, 100.0));
        assert_eq!(t.pan(), (0.0, 0.0));
        t.zoom_by(f32::MAX, (400.0, 300.0));
        assert_eq!(t.zoom(), MAX_ZOOM);
        t.pan_by((f32::MAX, -f32::MAX));
        let (x, y, w, h) = t.rect();
        assert!(x <= 0.0 && y <= 0.0 && x + w >= 800.0 && y + h >= 600.0);
        t.zoom_by(f32::MIN_POSITIVE, (0.0, 0.0));
        assert_eq!(t.rect(), transform().rect());
        t.reset();
        assert_eq!(t.pan(), (0.0, 0.0));
    }

    #[test]
    fn resize_preserves_center_and_fit() {
        let mut t = transform();
        t.resize((400.0, 300.0));
        assert_eq!(t.rect(), (0.0, 50.0, 400.0, 200.0));
        t.zoom_by(4.0, (200.0, 150.0));
        t.pan_by((100.0, 50.0));
        let old = t.rect();
        t.resize((800.0, 600.0));
        let new = t.rect();
        assert_eq!((200.0 - old.0) / old.2, (400.0 - new.0) / new.2);
        assert_eq!((150.0 - old.1) / old.3, (300.0 - new.1) / new.3);
    }

    #[test]
    fn invalid_input_does_not_poison_geometry() {
        assert!(MediaTransform::new((f32::NAN, 1.0), (1.0, 1.0)).is_none());
        let mut t = transform();
        t.zoom_by(f32::INFINITY, (0.0, 0.0));
        t.pan_by((f32::NAN, 0.0));
        assert_eq!(t.rect(), transform().rect());
        t.resize((0.0, f32::NAN));
        assert!(t.rect().0.is_finite());
    }
}
