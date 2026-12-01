//! Ownership-based pixel accounting, including allocations pinned outside LRUs.
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
pub(crate) struct PixelBudget {
    pub used: AtomicUsize,
    pub limit: AtomicUsize,
}
impl PixelBudget {
    pub fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self {
            used: AtomicUsize::new(0),
            limit: AtomicUsize::new(limit),
        })
    }
    pub fn reserve(self: &Arc<Self>, bytes: usize) -> Option<Arc<PixelLease>> {
        self.used
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                used.checked_add(bytes)
                    .filter(|sum| *sum <= self.limit.load(Ordering::Relaxed))
            })
            .ok()?;
        Some(Arc::new(PixelLease {
            budget: self.clone(),
            bytes,
        }))
    }
}
pub(crate) struct PixelLease {
    pub budget: Arc<PixelBudget>,
    pub(crate) bytes: usize,
}
impl Drop for PixelLease {
    fn drop(&mut self) {
        self.budget.used.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}
