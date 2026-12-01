//! Browser-host strip admission and refill policy. No document/resource cache.
use flow_publication::document::viewer::ViewerRevisions;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub scope: u32,
    pub revisions: ViewerRevisions,
    pub width: u32,
    pub viewport: u32,
    pub scale: f32,
    pub extent: f32,
}
impl Key {
    pub fn without_position(mut self) -> Self {
        self.revisions.position = 0;
        self
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Strip {
    pub key: Key,
    pub top: f32,
    pub height: f32,
}
impl Strip {
    /// Three viewports where possible, capped at four megapixels per backing.
    /// Two DOM backings plus the Rust staging buffer stay bounded independently
    /// of document length. Large viewports fall back to viewport presentation.
    pub fn plan(key: Key, position: f32) -> Option<Self> {
        let width = (key.width as f32 * key.scale).ceil();
        // Reserve one row for outward rounding, avoiding text resampling
        // when the region origin changes without exceeding the backing cap.
        let maximum_height = ((4.0 * 1024.0 * 1024.0 / width).floor() / key.scale).floor() - 1.0;
        let viewport = key.viewport as f32;
        let height = (viewport * 3.0)
            .min(maximum_height)
            .min(key.extent.max(viewport));
        if height < viewport || key.scale <= 0.0 || !height.is_finite() {
            return None;
        }
        let desired_top =
            (position - (height - viewport) * 0.5).clamp(0.0, (key.extent - height).max(0.0));
        let top = desired_top.floor();
        let height = (height + desired_top - top).ceil();
        Some(Self {
            key: key.without_position(),
            top,
            height,
        })
    }
    pub fn reusable(&self, key: Key, position: f32) -> bool {
        let guard = ((self.height - key.viewport as f32) * 0.25).max(0.0);
        self.key == key.without_position()
            && (self.top == 0.0 || position >= self.top + guard)
            && (self.top + self.height >= key.extent - 0.001
                || position + key.viewport as f32 <= self.top + self.height - guard)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key() -> Key {
        Key {
            scope: 1,
            revisions: ViewerRevisions::default(),
            width: 393,
            viewport: 587,
            scale: 3.0,
            extent: 100_000.0,
        }
    }
    #[test]
    fn strips_are_bounded_and_scroll_without_invalidating_pixels() {
        let k = key();
        let strip = Strip::plan(k, 2000.0).unwrap();
        assert!(strip.height >= k.viewport as f32);
        assert!(
            (k.width as f32 * k.scale).ceil() * (strip.height * k.scale).ceil()
                <= 4.0 * 1024.0 * 1024.0
        );
        let mut moved = k;
        moved.revisions.position += 1;
        assert!(strip.reusable(moved, 2001.0));
        assert!(!strip.reusable(k, strip.top + strip.height));
        moved.revisions.paint += 1;
        assert!(!strip.reusable(moved, 2001.0));
    }
    #[test]
    fn edges_short_documents_and_oversized_viewports() {
        let mut k = key();
        assert!(Strip::plan(k, 0.0).unwrap().reusable(k, 0.0));
        assert!(
            Strip::plan(k, k.extent - k.viewport as f32)
                .unwrap()
                .reusable(k, k.extent - k.viewport as f32)
        );
        k.extent += 0.25;
        let bottom = Strip::plan(k, k.extent - k.viewport as f32).unwrap();
        assert_eq!(bottom.top.fract(), 0.0);
        assert_eq!(bottom.height.fract(), 0.0);
        assert!(bottom.top + bottom.height >= k.extent);
        assert!(
            (k.width as f32 * k.scale).ceil() * (bottom.height * k.scale).ceil()
                <= 4.0 * 1024.0 * 1024.0
        );
        k.extent = 100.0;
        let strip = Strip::plan(k, 0.0).unwrap();
        assert_eq!(strip.top, 0.0);
        assert_eq!(strip.height, k.viewport as f32);
        k.scale = 100.0;
        assert!(Strip::plan(k, 0.0).is_none());
    }
}
