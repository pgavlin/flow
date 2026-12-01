//! Engine-owned SVG source and preparation storage.
use super::*;
use crate::{
    svg::{PreparedSvg, SvgFontEnvironment, SvgLimits},
    text::FontResource,
};

/// Configurable image-store policy. These are host defaults, not format limits.
#[derive(Clone, Debug)]
pub struct ImageResourceOptions {
    pub svg: SvgLimits,
    pub max_encoded_bytes: usize,
    pub max_image_pixels: u64,
    pub max_raster_axis: u32,
    pub max_svg_source_bytes: usize,
    pub max_svg_sources: usize,
    pub max_prepared_svgs: usize,
    pub source_pixel_bytes: usize,
    pub raster_variant_bytes: usize,
    /// Additional live allocation headroom for previews pinned outside the LRUs.
    pub pinned_pixel_bytes: usize,
    pub max_variant_aliases: usize,
    pub font_environment: Option<SvgFontEnvironment>,
}
impl ImageResourceOptions {
    pub(crate) fn pixel_bytes(&self) -> Option<usize> {
        self.source_pixel_bytes
            .checked_add(self.raster_variant_bytes)?
            .checked_add(self.pinned_pixel_bytes)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ImageResourceStats {
    pub source_bytes: usize,
    pub prepared_vectors: usize,
    pub cached_raster_bytes: usize,
    /// Includes allocations still held by lightboxes or other pixel clones.
    pub live_pixel_bytes: usize,
    pub outstanding_loads: usize,
}

impl Default for ImageResourceOptions {
    fn default() -> Self {
        Self {
            svg: SvgLimits::default(),
            max_encoded_bytes: 16 * 1024 * 1024,
            max_image_pixels: 50_000_000,
            max_raster_axis: 2048,
            max_svg_source_bytes: 16 * 1024 * 1024,
            max_svg_sources: 64,
            max_prepared_svgs: 8,
            source_pixel_bytes: 16 * 1024 * 1024,
            raster_variant_bytes: 16 * 1024 * 1024,
            pinned_pixel_bytes: 16 * 1024 * 1024,
            max_variant_aliases: 1024,
            font_environment: None,
        }
    }
}
/// Immutable encoded input. Media-type hints never bypass content validation.
#[derive(Clone)]
pub struct EncodedImage(pub Arc<[u8]>);
#[derive(Debug, thiserror::Error)]
pub enum ImageSourceError {
    #[error("stale image response")]
    StaleResponse,
    #[error("image exceeds resource policy")]
    Limit,
    #[error("SVG must be UTF-8")]
    Utf8,
    #[error(transparent)]
    Svg(#[from] crate::svg::SvgError),
    #[error(transparent)]
    Decode(#[from] image::ImageError),
}

impl From<Vec<u8>> for EncodedImage {
    fn from(bytes: Vec<u8>) -> Self {
        Self(bytes.into())
    }
}

pub(super) struct PreparedVector {
    tree: PreparedSvg,
    lease: Arc<budget::PixelLease>,
}
impl std::ops::Deref for PreparedVector {
    type Target = PreparedSvg;
    fn deref(&self) -> &PreparedSvg {
        &self.tree
    }
}

pub(super) type PreparedCell = std::sync::Mutex<Option<Arc<PreparedVector>>>;
#[derive(Default)]
pub(super) struct PreparedSlot(pub Arc<PreparedCell>);
impl PreparedSlot {
    pub fn is_some(&self) -> bool {
        self.0.lock().expect("SVG preparation slot").is_some()
    }
    pub fn as_ref(&self) -> Option<Arc<PreparedVector>> {
        self.0.lock().expect("SVG preparation slot").clone()
    }
    pub fn clear(&self) {
        self.0.lock().expect("SVG preparation slot").take();
    }
    pub fn set(&self, prepared: Arc<PreparedVector>) {
        *self.0.lock().expect("SVG preparation slot") = Some(prepared);
    }
}

pub(super) struct SourcePayload {
    pub text: Arc<str>,
    pub leases: Vec<Arc<budget::PixelLease>>,
    pub count: Arc<budget::PixelLease>,
    pub prepared: std::sync::Weak<PreparedCell>,
}
impl Drop for SourcePayload {
    fn drop(&mut self) {
        if let Some(slot) = self.prepared.upgrade() {
            slot.lock().expect("SVG preparation slot").take();
        }
    }
}
type SourceReservations = (Vec<Arc<budget::PixelLease>>, Arc<budget::PixelLease>);
pub(super) type SourceCell = std::sync::Mutex<Option<SourcePayload>>;
#[derive(Default)]
pub(super) struct SourceSlot(pub Arc<SourceCell>);
impl SourceSlot {
    pub fn len(&self) -> usize {
        self.0
            .lock()
            .expect("SVG source slot")
            .as_ref()
            .map_or(0, |p| p.text.len())
    }
    pub fn text(&self) -> Option<Arc<str>> {
        self.0
            .lock()
            .expect("SVG source slot")
            .as_ref()
            .map(|p| p.text.clone())
    }
    pub fn reservations(&self) -> Option<SourceReservations> {
        self.0
            .lock()
            .expect("SVG source slot")
            .as_ref()
            .map(|p| (p.leases.clone(), p.count.clone()))
    }
}

pub(super) struct SvgRecord {
    pub source: SourceSlot,
    pub prepared: PreparedSlot,
    pub intrinsic: (f32, f32),
    pub generated: bool,
    pub failure: Option<Arc<crate::svg::SvgError>>,
    pub metadata_dirty: bool,
    pub used: u64,
    pub document: Option<Arc<()>>,
}
#[derive(Default)]
pub(super) struct SvgStore {
    pub records: HashMap<String, SvgRecord>,
    pub options: ImageResourceOptions,
    fonts: Vec<FontResource>,
    environment: Option<SvgFontEnvironment>,
    fontdb: Arc<resvg::usvg::fontdb::Database>,
    font_error: bool,
}
impl ImageCache {
    pub(crate) fn resource_context(&self) -> ImageResourceContext {
        let mut context = self.context.clone();
        context.options = self.svg.options.clone();
        context
    }
    pub(crate) fn set_resource_context(
        &mut self,
        context: ImageResourceContext,
    ) -> Result<(), crate::svg::SvgError> {
        if (self.pixel_budget.used.load(Ordering::Relaxed) > 0
            && !Arc::ptr_eq(&self.pixel_budget, &context.pixels))
            || !self.svg.records.is_empty()
            || self.source_image_bytes != 0
            || self.scaled_image_bytes != 0
        {
            return Err(crate::svg::SvgError::Limit);
        }
        self.svg.options = context.options.clone();
        self.pixel_budget = context.pixels.clone();
        self.context = context;
        Ok(())
    }

    fn preparation_lease(&mut self, key: &str) -> Option<Arc<budget::PixelLease>> {
        if let Some(prepared) = self
            .svg
            .records
            .get(key)
            .and_then(|record| record.prepared.as_ref())
        {
            return Some(prepared.lease.clone());
        }
        loop {
            if let Some(lease) = self.context.reserve_preparation() {
                return Some(lease);
            }
            let candidate = self
                .svg
                .records
                .iter()
                .filter(|(_, record)| record.prepared.is_some())
                .min_by_key(|(_, r)| r.used)
                .map(|(key, _)| key.clone())?;
            self.svg.records.get_mut(&candidate)?.prepared.clear();
        }
    }
    pub(crate) fn resource_options(&self) -> &ImageResourceOptions {
        &self.svg.options
    }
    pub(crate) fn set_resource_options(
        &mut self,
        options: ImageResourceOptions,
    ) -> Result<(), crate::svg::SvgError> {
        let pixel_limit = options.pixel_bytes().ok_or(crate::svg::SvgError::Limit)?;
        if self.pixel_budget.used.load(Ordering::Relaxed) > pixel_limit {
            return Err(crate::svg::SvgError::Limit);
        }
        if self.context.scratch.used.load(Ordering::Relaxed) > options.svg.max_intermediate_bytes {
            return Err(crate::svg::SvgError::Limit);
        }
        if self.context.source_bytes.used.load(Ordering::Relaxed) > options.max_svg_source_bytes
            || self.context.sources.used.load(Ordering::Relaxed) > options.max_svg_sources
            || self.context.preparations.used.load(Ordering::Relaxed) > options.max_prepared_svgs
        {
            return Err(crate::svg::SvgError::Limit);
        }
        let generated: Vec<_> = self.svg.records.values().filter(|r| r.generated).collect();
        if generated.len() > options.max_svg_sources
            || generated.iter().map(|r| r.source.len()).sum::<usize>()
                > options.max_svg_source_bytes
        {
            return Err(crate::svg::SvgError::Limit);
        }
        self.pixel_budget
            .limit
            .store(pixel_limit, Ordering::Relaxed);
        self.context
            .source_bytes
            .limit
            .store(options.max_svg_source_bytes, Ordering::Relaxed);
        self.context
            .sources
            .limit
            .store(options.max_svg_sources, Ordering::Relaxed);
        self.context
            .preparations
            .limit
            .store(options.max_prepared_svgs, Ordering::Relaxed);
        self.context
            .scratch
            .limit
            .store(options.svg.max_intermediate_bytes, Ordering::Relaxed);
        self.context.options = options.clone();
        self.svg.options = options;
        for record in self.svg.records.values_mut() {
            record.metadata_dirty = true;
            record.failure = None;
            record.prepared.clear();
        }
        self.clear_scaled_images();
        self.evict_source_images();
        while self.svg.records.len() > self.svg.options.max_svg_sources
            || self
                .svg
                .records
                .values()
                .map(|r| r.source.len())
                .sum::<usize>()
                > self.svg.options.max_svg_source_bytes
        {
            let key = self
                .svg
                .records
                .iter()
                .filter(|(_, r)| !r.generated)
                .min_by_key(|(_, r)| r.used)
                .map(|(k, _)| k.clone())
                .unwrap();
            self.svg.records.remove(&key);
        }
        Ok(())
    }

    pub(crate) fn configure_svg_fonts(
        &mut self,
        fonts: Vec<FontResource>,
        preferred: &[String],
        code: &[String],
    ) {
        let mut db = resvg::usvg::fontdb::Database::new();
        for font in &fonts {
            db.load_font_source(resvg::usvg::fontdb::Source::Binary(font.backing()));
        }
        let exists = |name: &str| {
            db.faces()
                .any(|f| f.families.iter().any(|(n, _)| n == name))
        };
        let default = preferred.iter().find(|n| exists(n)).cloned().or_else(|| {
            db.faces()
                .next()
                .and_then(|f| f.families.first())
                .map(|(n, _)| n.clone())
        });
        let environment = self.svg.options.font_environment.clone().or_else(|| {
            default.map(|name| {
                let mut env = SvgFontEnvironment::new(name);
                if let Some(name) = code.iter().find(|n| exists(n)) {
                    env.monospace = name.clone();
                }
                for name in preferred.iter().chain(code) {
                    if exists(name) && !env.fallbacks.contains(name) {
                        env.fallbacks.push(name.clone());
                    }
                }
                env
            })
        });
        if self
            .svg
            .fonts
            .iter()
            .map(FontResource::digest)
            .eq(fonts.iter().map(FontResource::digest))
            && self.svg.environment == environment
        {
            return;
        }
        self.svg.font_error = environment
            .as_ref()
            .is_some_and(|env| env.configure(&mut db).is_err());
        self.svg.fontdb = Arc::new(db);
        self.svg.fonts = fonts;
        self.svg.environment = environment;
        for record in self.svg.records.values_mut() {
            record.metadata_dirty = true;
            record.failure = None;
            record.prepared.clear();
        }
        self.clear_scaled_images();
    }

    fn prepare_svg(&self, source: &str) -> Result<PreparedSvg, crate::svg::SvgError> {
        let env = self
            .svg
            .environment
            .clone()
            .unwrap_or_else(|| SvgFontEnvironment::new("unregistered"));
        if self.svg.font_error {
            return Err(crate::svg::SvgError::Fonts);
        }
        if self.svg.fonts.len() > self.svg.options.svg.max_fonts
            || self
                .svg
                .fonts
                .iter()
                .map(|f| f.bytes().len())
                .sum::<usize>()
                > self.svg.options.svg.max_font_bytes
        {
            return Err(crate::svg::SvgError::Limit);
        }
        let mut limits = self.svg.options.svg;
        limits.max_raster_axis = limits.max_raster_axis.min(self.svg.options.max_raster_axis);
        limits.max_raster_pixels = limits
            .max_raster_pixels
            .min((self.svg.options.raster_variant_bytes / 4) as u64);
        PreparedSvg::prepare_with_database(source, &env, limits, self.svg.fontdb.clone())
    }

    pub(crate) fn register_svg_source(
        &mut self,
        mut request: ImageRequest,
        source: Arc<str>,
        generated: bool,
    ) -> Result<bool, crate::svg::SvgError> {
        if source.len() > self.svg.options.max_svg_source_bytes
            || source.len() > self.svg.options.svg.max_source_bytes
        {
            return Err(crate::svg::SvgError::Limit);
        }
        if generated {
            request.generated_scope = self
                .document_identity
                .as_ref()
                .map(|identity| Arc::as_ptr(identity) as usize as u64);
        }
        let key = request.key();
        let options = &self.svg.options;
        if source.len() > options.max_svg_source_bytes
            || options.max_svg_sources == 0
            || options.max_prepared_svgs == 0
        {
            return Err(crate::svg::SvgError::Limit);
        }
        // Generated sources are non-evictable: never lose the only reproducible
        // copy and accidentally fall through to host acquisition.
        loop {
            let bytes: usize = self
                .svg
                .records
                .iter()
                .filter(|(k, _)| *k != &key)
                .map(|(_, r)| r.source.len())
                .sum();
            let count = self.svg.records.len() - usize::from(self.svg.records.contains_key(&key));
            if bytes <= self.svg.options.max_svg_source_bytes - source.len()
                && count < self.svg.options.max_svg_sources
            {
                break;
            }
            let candidate = self
                .svg
                .records
                .iter()
                .filter(|(k, r)| *k != &key && !r.generated)
                .min_by_key(|(_, r)| r.used)
                .map(|(k, _)| k.clone())
                .ok_or(crate::svg::SvgError::Limit)?;
            self.svg.records.remove(&candidate);
            if let Some(image) = self.images.get_mut(&candidate) {
                image.pixels_request = RequestState::Unknown;
            }
        }
        let mut source_leases = self
            .svg
            .records
            .get(&key)
            .and_then(|r| r.source.reservations())
            .map(|r| r.0)
            .unwrap_or_default();
        let charged = source_leases.iter().map(|lease| lease.bytes).sum::<usize>();
        let needed = if source.len() > charged {
            source
                .len()
                .max(charged.saturating_mul(2))
                .min(self.svg.options.max_svg_source_bytes)
                - charged
        } else {
            0
        };
        let count_lease = loop {
            let bytes = if needed == 0 {
                None
            } else {
                self.context.source_bytes.reserve(needed)
            };
            let count = self
                .svg
                .records
                .get(&key)
                .and_then(|r| r.source.reservations())
                .map(|r| r.1)
                .or_else(|| self.context.sources.reserve(1));
            if let Some(count) = count.as_ref().filter(|_| needed == 0 || bytes.is_some()) {
                if let Some(bytes) = bytes {
                    source_leases.push(bytes);
                }
                break count.clone();
            }
            drop(bytes);
            drop(count);
            if self.context.evict_source() {
                continue;
            }
            let candidate = self
                .svg
                .records
                .iter()
                .filter(|(k, r)| *k != &key && !r.generated)
                .min_by_key(|(_, r)| r.used)
                .map(|(k, _)| k.clone())
                .ok_or(crate::svg::SvgError::Limit)?;
            self.svg.records.remove(&candidate);
        };
        let lease = self
            .preparation_lease(&key)
            .ok_or(crate::svg::SvgError::Limit)?;
        let prepared = Arc::new(PreparedVector {
            tree: self.prepare_svg(&source)?,
            lease,
        });
        let intrinsic = prepared.intrinsic_size();
        let changed = self.images.get(&key).is_none_or(|image| {
            image
                .intrinsic
                .or_else(|| image.dimensions.map(|(w, h)| (w as f32, h as f32)))
                != Some(intrinsic)
        }) || self
            .svg
            .records
            .get(&key)
            .is_some_and(|r| r.intrinsic != intrinsic);
        if let Some(old) = self.images.remove(&key) {
            self.remove_scaled_image(old.id);
            if let Some(pixels) = old.pixels {
                self.source_image_bytes = self
                    .source_image_bytes
                    .saturating_sub(pixels.retained_bytes());
            }
        }
        let mut image = CachedImage::unknown(self.allocate_image_id(), request);
        image.dimensions = Some((intrinsic.0.ceil() as u32, intrinsic.1.ceil() as u32));
        image.intrinsic = Some(intrinsic);
        let same_address = |r: &ImageRequest| {
            r.url == image.request.url
                && r.namespace == image.request.namespace
                && r.resource_base == image.request.resource_base
        };
        self.pending_loads
            .retain(|_, r| r.key() != key && !(generated && same_address(r)));
        self.metadata_requests
            .retain(|r| r.key() != key && !(generated && same_address(r)));
        self.pixel_requests
            .retain(|r| r.key() != key && !(generated && same_address(r)));
        self.images.insert(key.clone(), image);
        self.use_clock = self.use_clock.wrapping_add(1);
        let prepared_slot = PreparedSlot::default();
        prepared_slot.set(prepared);
        self.context.touch_preparation(&prepared_slot);
        self.svg.records.insert(
            key,
            SvgRecord {
                source: {
                    let slot = SourceSlot::default();
                    *slot.0.lock().expect("SVG source slot") = Some(SourcePayload {
                        text: source,
                        leases: source_leases,
                        count: count_lease,
                        prepared: std::sync::Arc::downgrade(&prepared_slot.0),
                    });
                    if !generated {
                        self.context.touch_source(&slot);
                    }
                    slot
                },
                prepared: prepared_slot,
                intrinsic,
                generated,
                failure: None,
                metadata_dirty: false,
                used: self.use_clock,
                document: if generated {
                    self.document_identity.clone()
                } else {
                    None
                },
            },
        );
        self.trim_svg_preparations();
        Ok(changed)
    }
    fn trim_svg_preparations(&mut self) {
        while self
            .svg
            .records
            .values()
            .filter(|r| r.prepared.is_some())
            .count()
            > self.svg.options.max_prepared_svgs
        {
            let key = self
                .svg
                .records
                .iter()
                .filter(|(_, r)| r.prepared.is_some())
                .min_by_key(|(_, r)| r.used)
                .map(|(k, _)| k.clone())
                .unwrap();
            self.svg.records.get_mut(&key).unwrap().prepared.clear();
        }
    }
    pub(crate) fn has_svg(&self, request: &ImageRequest) -> bool {
        self.svg
            .records
            .get(&request.key())
            .is_some_and(|r| r.source.len() > 0 || r.prepared.is_some())
    }
    pub(super) fn ensure_svg_prepared(&mut self, key: &str) -> Option<Arc<PreparedVector>> {
        if let Some(prepared) = self.svg.records.get(key)?.prepared.as_ref() {
            return Some(prepared);
        }
        if self.svg.records.get(key)?.failure.is_some() {
            return None;
        }
        let source = self.svg.records.get(key)?.source.text()?;
        let lease = self.preparation_lease(key)?;
        let tree = match self.prepare_svg(&source) {
            Ok(tree) => tree,
            Err(error) => {
                self.svg.records.get_mut(key)?.failure = Some(Arc::new(error));
                return None;
            }
        };
        let prepared = Arc::new(PreparedVector { tree, lease });
        let intrinsic = prepared.intrinsic_size();
        let record = self.svg.records.get_mut(key)?;
        record.prepared.set(prepared.clone());
        record.intrinsic = intrinsic;
        record.metadata_dirty = false;
        self.context.touch_preparation(&record.prepared);
        if let Some(image) = self.images.get_mut(key) {
            image.intrinsic = Some(intrinsic);
            image.dimensions = Some((intrinsic.0.ceil() as u32, intrinsic.1.ceil() as u32));
        }
        Some(prepared)
    }

    pub(super) fn svg_pixels(
        &mut self,
        key: &str,
        width: u32,
        height: u32,
    ) -> Option<Arc<ImagePixels>> {
        let id = self.images.get(key)?.id;
        let prepared = self.ensure_svg_prepared(key)?;
        self.use_clock = self.use_clock.wrapping_add(1);
        let record = self.svg.records.get_mut(key)?;
        record.used = self.use_clock;
        self.context.touch_preparation(&record.prepared);
        if !record.generated {
            self.context.touch_source(&record.source);
        }
        let effective = prepared.raster_size(width, height).ok()?;
        if let Some(pixels) = self
            .scaled_images
            .get(&(id, effective.0, effective.1))
            .cloned()
        {
            self.variant_aliases.put((id, width, height), effective);
            while self.variant_aliases.len() > self.svg.options.max_variant_aliases {
                self.variant_aliases.pop_lru();
            }
            return Some(pixels);
        }
        let bytes = (effective.0 as usize)
            .checked_mul(effective.1 as usize)?
            .checked_mul(4)?;
        let lease = self.pixel_lease(bytes)?;
        let scratch = prepared.raster_scratch_bytes(width, height).ok()?;
        let _scratch = self.context.scratch.reserve(scratch)?;
        let mut pixels = prepared.rasterize(width, height).ok()?;
        pixels.lease = Some(lease);
        let pixels = Arc::new(pixels);
        let pixels = self.cache_scaled((id, effective.0, effective.1), pixels)?;
        self.variant_aliases.put((id, width, height), effective);
        while self.variant_aliases.len() > self.svg.options.max_variant_aliases {
            self.variant_aliases.pop_lru();
        }
        self.trim_svg_preparations();
        Some(pixels)
    }
}
