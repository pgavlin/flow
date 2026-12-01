//! Shared admission budgets for foreground/background image owners.
use super::{ImageResourceOptions, budget::PixelBudget};
use super::{
    budget::PixelLease,
    svg_sources::{PreparedCell, PreparedSlot, SourceCell, SourceSlot},
};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, Weak};
type PreparationLru = Mutex<VecDeque<Weak<PreparedCell>>>;
type SourceLru = Mutex<VecDeque<Weak<SourceCell>>>;

/// Shared resource admission context. Share this between renderers to enforce an
/// aggregate budget, rather than multiplying a full budget for every viewer.
#[derive(Clone)]
pub struct ImageResourceContext {
    pub(crate) options: ImageResourceOptions,
    pub(crate) pixels: Arc<PixelBudget>,
    pub(crate) source_bytes: Arc<PixelBudget>,
    pub(crate) sources: Arc<PixelBudget>,
    pub(crate) preparations: Arc<PixelBudget>,
    pub(crate) scratch: Arc<PixelBudget>,
    preparation_lru: Arc<PreparationLru>,
    source_lru: Arc<SourceLru>,
}
impl ImageResourceContext {
    pub(super) fn touch_source(&self, slot: &SourceSlot) {
        let pointer = Arc::as_ptr(&slot.0);
        let mut lru = self.source_lru.lock().expect("SVG source LRU");
        lru.retain(|entry| entry.strong_count() > 0 && entry.as_ptr() != pointer);
        lru.push_back(Arc::downgrade(&slot.0));
    }
    pub(super) fn evict_source(&self) -> bool {
        loop {
            let Some(candidate) = self.source_lru.lock().expect("SVG source LRU").pop_front()
            else {
                return false;
            };
            if let Some(slot) = candidate.upgrade()
                && slot.lock().expect("SVG source slot").take().is_some()
            {
                return true;
            }
        }
    }
    pub(super) fn touch_preparation(&self, slot: &PreparedSlot) {
        let pointer = Arc::as_ptr(&slot.0);
        let mut lru = self.preparation_lru.lock().expect("SVG preparation LRU");
        lru.retain(|entry| entry.strong_count() > 0 && entry.as_ptr() != pointer);
        lru.push_back(Arc::downgrade(&slot.0));
    }
    pub(super) fn reserve_preparation(&self) -> Option<Arc<PixelLease>> {
        loop {
            if let Some(lease) = self.preparations.reserve(1) {
                return Some(lease);
            }
            let candidate = self
                .preparation_lru
                .lock()
                .expect("SVG preparation LRU")
                .pop_front()?;
            if let Some(slot) = candidate.upgrade() {
                slot.lock().expect("SVG preparation slot").take();
            }
        }
    }
    pub fn new(options: ImageResourceOptions) -> Result<Self, crate::svg::SvgError> {
        Ok(Self {
            pixels: PixelBudget::new(options.pixel_bytes().ok_or(crate::svg::SvgError::Limit)?),
            source_bytes: PixelBudget::new(options.max_svg_source_bytes),
            sources: PixelBudget::new(options.max_svg_sources),
            preparations: PixelBudget::new(options.max_prepared_svgs),
            scratch: PixelBudget::new(options.svg.max_intermediate_bytes),
            preparation_lru: Default::default(),
            source_lru: Default::default(),
            options,
        })
    }
}
