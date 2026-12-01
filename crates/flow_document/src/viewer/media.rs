//! Document-semantic image targeting; no presentation or gesture policy.
use super::*;
use crate::{layout::AtomicLayoutKind, pagination::PageFragment};
impl DocumentViewer {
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
}
