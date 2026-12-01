use crate::{layout::ImageMetrics, pixels::PixelFormat};
use image::{RgbaImage, imageops::FilterType};
use lru::LruCache;
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
mod budget;
mod context;
pub use context::ImageResourceContext;
#[cfg(test)]
mod resource_tests;
mod svg_sources;
pub use svg_sources::{EncodedImage, ImageResourceOptions, ImageResourceStats, ImageSourceError};
const BYTES_PER_PIXEL: usize = 4;
static NEXT_IMAGE_RESOURCE_ID: AtomicU64 = AtomicU64::new(1);

fn next_image_resource_id() -> u64 {
    NEXT_IMAGE_RESOURCE_ID.fetch_add(1, Ordering::Relaxed)
}

/// Immutable decoded image pixels with host-selected backing, stride, and channel order.
///
/// The backing may be owned bytes, a memory map, or a platform resource handle whose
/// [`AsRef`] implementation exposes stable bytes. Cloning this value only clones the
/// shared backing handle.
#[derive(Clone)]
pub struct ImagePixels {
    width: u32,
    height: u32,
    stride: usize,
    format: PixelFormat,
    resource_id: u64,
    data: Arc<dyn AsRef<[u8]> + Send + Sync>,
    lease: Option<Arc<budget::PixelLease>>,
}

impl ImagePixels {
    pub fn from_rgba(width: u32, height: u32, data: Vec<u8>) -> Option<Self> {
        let stride = (width as usize).checked_mul(BYTES_PER_PIXEL)?;
        Self::from_backing(width, height, stride, PixelFormat::Rgba8888, data)
    }

    /// Wraps arbitrary shared, immutable decoded pixel backing without copying it.
    pub fn from_backing(
        width: u32,
        height: u32,
        stride: usize,
        format: PixelFormat,
        data: impl AsRef<[u8]> + Send + Sync + 'static,
    ) -> Option<Self> {
        let row_bytes = (width as usize).checked_mul(BYTES_PER_PIXEL)?;
        if width == 0 || height == 0 || stride < row_bytes {
            return None;
        }
        let required = (height as usize - 1)
            .checked_mul(stride)?
            .checked_add(row_bytes)?;
        if data.as_ref().len() < required {
            return None;
        }
        Some(Self {
            width,
            height,
            stride,
            format,
            resource_id: next_image_resource_id(),
            data: Arc::new(data),
            lease: None,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn stride(&self) -> usize {
        self.stride
    }

    pub fn format(&self) -> PixelFormat {
        self.format
    }

    pub fn resource_id(&self) -> u64 {
        self.resource_id
    }

    pub fn pixels(&self) -> &[u8] {
        self.data.as_ref().as_ref()
    }

    fn retained_bytes(&self) -> usize {
        self.pixels().len()
    }

    fn resized_rgba(&self, width: u32, height: u32) -> RgbaImage {
        let row_bytes = self.width as usize * BYTES_PER_PIXEL;
        if self.format == PixelFormat::Rgba8888 && self.stride == row_bytes {
            let source = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(
                self.width,
                self.height,
                self.pixels(),
            )
            .unwrap();
            return image::imageops::resize(&source, width, height, FilterType::Lanczos3);
        }
        image::imageops::resize(&self.to_rgba_image(), width, height, FilterType::Lanczos3)
    }

    fn to_rgba_image(&self) -> RgbaImage {
        let row_bytes = self.width as usize * BYTES_PER_PIXEL;
        let mut rgba = vec![0; row_bytes * self.height as usize];
        for y in 0..self.height as usize {
            let source = &self.pixels()[y * self.stride..y * self.stride + row_bytes];
            let target = &mut rgba[y * row_bytes..(y + 1) * row_bytes];
            match self.format {
                PixelFormat::Rgba8888 => target.copy_from_slice(source),
                PixelFormat::Bgra8888 => {
                    for (target, source) in target.chunks_exact_mut(4).zip(source.chunks_exact(4)) {
                        target.copy_from_slice(&[source[2], source[1], source[0], source[3]]);
                    }
                }
            }
        }
        RgbaImage::from_raw(self.width, self.height, rgba).unwrap()
    }
}

impl From<RgbaImage> for ImagePixels {
    fn from(image: RgbaImage) -> Self {
        let (width, height) = image.dimensions();
        Self {
            width,
            height,
            stride: width as usize * BYTES_PER_PIXEL,
            format: PixelFormat::Rgba8888,
            resource_id: next_image_resource_id(),
            data: Arc::new(image.into_raw()),
            lease: None,
        }
    }
}

/// The frontend-neutral identity of an image referenced by a document.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ImageRequest {
    pub url: String,
    /// Opaque cache scope. Never an acquisition address.
    pub namespace: Option<String>,
    pub resource_base: Option<String>,
    /// Preferred decoded pixel dimensions. Metadata requests leave these unset.
    pub desired_width: Option<u32>,
    pub desired_height: Option<u32>,
    /// Opaque acquisition ticket. Identity-only requests have no ticket.
    load_id: Option<u64>,
    generated_scope: Option<u64>,
}

impl ImageRequest {
    pub fn new(url: impl Into<String>, resource_base: Option<String>) -> Self {
        Self {
            url: url.into(),
            namespace: None,
            resource_base,
            desired_width: None,
            desired_height: None,
            load_id: None,
            generated_scope: None,
        }
    }

    fn for_pixels(&self, width: u32, height: u32) -> Self {
        let mut request = self.clone();
        request.desired_width = Some(width);
        request.desired_height = Some(height);
        request
    }

    pub(crate) fn key(&self) -> String {
        let key = resource_key(&self.url, self.resource_base.as_deref());
        let key = match self.generated_scope {
            Some(scope) => format!("\0generated:{scope}:{key}"),
            None => key,
        };
        match &self.namespace {
            Some(namespace) => format!("\0scope:{}:{namespace}{key}", namespace.len()),
            None => key,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum RequestState {
    #[default]
    Unknown,
    Pending,
    Failed,
}

struct CachedImage {
    id: u64,
    request: ImageRequest,
    dimensions: Option<(u32, u32)>,
    intrinsic: Option<(f32, f32)>,
    pixels: Option<Arc<ImagePixels>>,
    last_source_use: u64,
    metadata_request: RequestState,
    pixels_request: RequestState,
}

impl CachedImage {
    fn unknown(id: u64, request: ImageRequest) -> Self {
        Self {
            id,
            request,
            dimensions: None,
            intrinsic: None,
            pixels: None,
            last_source_use: 0,
            metadata_request: RequestState::Unknown,
            pixels_request: RequestState::Unknown,
        }
    }
}

pub struct ImageCache {
    pub(crate) namespace: Option<String>,
    images: HashMap<String, CachedImage>,
    metadata_requests: Vec<ImageRequest>,
    pixel_requests: Vec<ImageRequest>,
    scaled_images: LruCache<(u64, u32, u32), Arc<ImagePixels>>,
    variant_aliases: LruCache<(u64, u32, u32), (u32, u32)>,
    source_image_bytes: usize,
    scaled_image_bytes: usize,
    use_clock: u64,
    next_image_id: u64,
    pending_loads: HashMap<u64, ImageRequest>,
    svg: svg_sources::SvgStore,
    document_identity: Option<Arc<()>>,
    pixel_budget: Arc<budget::PixelBudget>,
    context: ImageResourceContext,
}

impl Default for ImageCache {
    fn default() -> Self {
        let context = ImageResourceContext::new(ImageResourceOptions::default()).unwrap();
        Self {
            namespace: None,
            images: HashMap::new(),
            metadata_requests: Vec::new(),
            pixel_requests: Vec::new(),
            scaled_images: LruCache::unbounded(),
            variant_aliases: LruCache::unbounded(),
            source_image_bytes: 0,
            scaled_image_bytes: 0,
            use_clock: 0,
            next_image_id: 0,
            pending_loads: HashMap::new(),
            svg: Default::default(),
            document_identity: None,
            pixel_budget: context.pixels.clone(),
            context,
        }
    }
}

impl ImageCache {
    pub(crate) fn request(&self, url: &str, base: Option<&str>) -> ImageRequest {
        let mut request = ImageRequest::new(url, base.map(str::to_owned));
        request.namespace.clone_from(&self.namespace);
        if let Some(identity) = &self.document_identity {
            request.generated_scope = Some(Arc::as_ptr(identity) as usize as u64);
            if !self.svg.records.contains_key(&request.key()) {
                request.generated_scope = None;
            }
        }
        request
    }

    pub(crate) fn issue_load(&mut self, mut request: ImageRequest) -> ImageRequest {
        request.load_id = Some(next_image_resource_id());
        self.pending_loads
            .insert(request.load_id.unwrap(), request.clone());
        request
    }

    pub(crate) fn intrinsic_size(&mut self, request: &ImageRequest) -> Option<(f32, f32)> {
        let key = request.key();
        if self.svg.records.get(&key).is_some_and(|r| r.metadata_dirty) {
            self.ensure_svg_prepared(&key);
        }
        self.images.get(&key)?.intrinsic
    }

    pub(crate) fn media_failure(
        &self,
        request: &ImageRequest,
    ) -> Option<crate::viewer::MediaFailure> {
        if let Some(record) = self.svg.records.get(&request.key())
            && let Some(error) = &record.failure
        {
            return Some(crate::viewer::MediaFailure::Preparation(error.to_string()));
        }
        self.images.get(&request.key()).and_then(|image| {
            if image.metadata_request == RequestState::Failed {
                Some(crate::viewer::MediaFailure::Acquisition { metadata: true })
            } else if image.pixels_request == RequestState::Failed {
                Some(crate::viewer::MediaFailure::Acquisition { metadata: false })
            } else {
                None
            }
        })
    }

    pub(crate) fn source_generation(&self, request: &ImageRequest) -> Option<u64> {
        self.images.get(&request.key()).map(|image| image.id)
    }

    pub(crate) fn accepts(&self, request: &ImageRequest) -> bool {
        request
            .load_id
            .and_then(|id| self.pending_loads.get(&id))
            .is_some_and(|pending| pending == request)
    }

    pub(crate) fn complete_load(&mut self, request: &ImageRequest) {
        if let Some(id) = request.load_id {
            self.pending_loads.remove(&id);
        }
    }

    pub(crate) fn cancel_loads(&mut self) {
        self.pending_loads.clear();
        self.metadata_requests.clear();
        self.pixel_requests.clear();
        for image in self.images.values_mut() {
            if image.metadata_request == RequestState::Pending {
                image.metadata_request = RequestState::Unknown;
            }
            if image.pixels_request == RequestState::Pending {
                image.pixels_request = RequestState::Unknown;
            }
        }
    }

    pub(crate) fn enter_document(&mut self, identity: Arc<()>) {
        if self
            .document_identity
            .as_ref()
            .is_none_or(|old| !Arc::ptr_eq(old, &identity))
        {
            self.cancel_loads();
            let had_previous = self.document_identity.is_some();
            self.document_identity = Some(identity);
            let mut references = HashMap::<usize, usize>::new();
            for record in self.svg.records.values() {
                if let Some(owner) = &record.document {
                    *references.entry(Arc::as_ptr(owner) as usize).or_default() += 1;
                }
            }
            let dead: Vec<_> = self
                .svg
                .records
                .iter()
                .filter(|(_, r)| {
                    r.document.as_ref().is_some_and(|owner| {
                        Arc::strong_count(owner) == references[&(Arc::as_ptr(owner) as usize)]
                    })
                })
                .map(|(key, _)| key.clone())
                .collect();
            for key in dead {
                self.svg.records.remove(&key);
                if let Some(image) = self.images.remove(&key) {
                    self.remove_scaled_image(image.id);
                }
            }
            if had_previous {
                // Cold metadata from retired documents must not accumulate outside
                // the bounded source/raster stores. Current-document metadata is
                // retained through ordinary trimming and font/policy changes.
                let raster_ids: std::collections::HashSet<_> =
                    self.scaled_images.iter().map(|(k, _)| k.0).collect();
                self.images.retain(|key, image| {
                    image.pixels.is_some()
                        || raster_ids.contains(&image.id)
                        || self.svg.records.contains_key(key)
                });
            }
        }
    }

    fn allocate_image_id(&mut self) -> u64 {
        self.next_image_id = self.next_image_id.wrapping_add(1).max(1);
        self.next_image_id
    }

    fn clear_scaled_images(&mut self) {
        self.scaled_images.clear();
        self.variant_aliases.clear();
        self.scaled_image_bytes = 0;
    }

    fn remove_scaled_image(&mut self, id: u64) {
        let aliases: Vec<_> = self
            .variant_aliases
            .iter()
            .filter(|(key, _)| key.0 == id)
            .map(|(key, _)| *key)
            .collect();
        for key in aliases {
            self.variant_aliases.pop(&key);
        }
        let keys: Vec<_> = self
            .scaled_images
            .iter()
            .filter(|(key, _)| key.0 == id)
            .map(|(key, _)| *key)
            .collect();
        for key in keys {
            if let Some(pixels) = self.scaled_images.pop(&key) {
                self.scaled_image_bytes = self
                    .scaled_image_bytes
                    .saturating_sub(pixels.retained_bytes());
            }
        }
    }

    fn pixel_lease(&mut self, bytes: usize) -> Option<Arc<budget::PixelLease>> {
        if let Some(lease) = self.pixel_budget.reserve(bytes) {
            return Some(lease);
        }
        self.clear_scaled_images();
        loop {
            if let Some(lease) = self.pixel_budget.reserve(bytes) {
                return Some(lease);
            }
            let key = self
                .images
                .iter()
                .filter(|(_, image)| image.pixels.is_some())
                .min_by_key(|(_, image)| image.last_source_use)
                .map(|(key, _)| key.clone())?;
            let image = self.images.get_mut(&key)?;
            let old = image.pixels.take()?;
            self.source_image_bytes = self.source_image_bytes.saturating_sub(old.retained_bytes());
            image.pixels_request = RequestState::Unknown;
        }
    }

    fn charge_pixels(&mut self, mut pixels: ImagePixels) -> Option<ImagePixels> {
        if pixels
            .lease
            .as_ref()
            .is_some_and(|lease| Arc::ptr_eq(&lease.budget, &self.pixel_budget))
        {
            return Some(pixels);
        }
        pixels.lease = Some(self.pixel_lease(pixels.retained_bytes())?);
        Some(pixels)
    }

    fn cache_scaled(
        &mut self,
        key: (u64, u32, u32),
        pixels: Arc<ImagePixels>,
    ) -> Option<Arc<ImagePixels>> {
        let bytes = pixels.retained_bytes();
        if bytes > self.svg.options.raster_variant_bytes {
            return None;
        }
        while self.scaled_image_bytes.saturating_add(bytes) > self.svg.options.raster_variant_bytes
        {
            let (_, old) = self.scaled_images.pop_lru()?;
            self.scaled_image_bytes = self.scaled_image_bytes.saturating_sub(old.retained_bytes());
        }
        let pixels = Arc::new(self.charge_pixels(pixels.as_ref().clone())?);
        if let Some(old) = self.scaled_images.put(key, pixels.clone()) {
            self.scaled_image_bytes = self.scaled_image_bytes.saturating_sub(old.retained_bytes());
        }
        self.scaled_image_bytes += bytes;
        Some(pixels)
    }

    pub(crate) fn resource_stats(&self) -> ImageResourceStats {
        ImageResourceStats {
            source_bytes: self.context.source_bytes.used.load(Ordering::Relaxed),
            prepared_vectors: self.context.preparations.used.load(Ordering::Relaxed),
            cached_raster_bytes: self.scaled_image_bytes,
            live_pixel_bytes: self.pixel_budget.used.load(Ordering::Relaxed),
            outstanding_loads: self.pending_loads.len(),
        }
    }

    fn evict_source_images(&mut self) {
        while self.source_image_bytes > self.svg.options.source_pixel_bytes {
            let Some(key) = self
                .images
                .iter()
                .filter(|(_, image)| image.pixels.is_some())
                .min_by_key(|(_, image)| image.last_source_use)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            let image = self.images.get_mut(&key).unwrap();
            if let Some(pixels) = image.pixels.take() {
                self.source_image_bytes = self
                    .source_image_bytes
                    .saturating_sub(pixels.retained_bytes());
                image.pixels_request = RequestState::Unknown;
            }
        }
    }

    pub fn trim(&mut self) {
        self.cancel_loads();
        for record in self.svg.records.values_mut() {
            record.prepared.clear();
        }
        self.svg.records.retain(|_, record| record.generated);
        self.clear_scaled_images();
        for image in self.images.values_mut() {
            image.pixels = None;
            image.pixels_request = RequestState::Unknown;
        }
        self.source_image_bytes = 0;
    }

    pub fn register(&mut self, request: ImageRequest, pixels: impl Into<ImagePixels>) -> bool {
        let pixels = pixels.into();
        if !valid_dimensions(
            pixels.width(),
            pixels.height(),
            self.svg.options.max_image_pixels,
        ) || pixels.retained_bytes() > self.svg.options.source_pixel_bytes
        {
            return false;
        }
        let Some(pixels) = self.charge_pixels(pixels) else {
            return false;
        };
        let key = request.key();
        if self.svg.records.get(&key).is_some_and(|r| r.generated) {
            return false;
        }
        self.svg.records.remove(&key);
        self.pending_loads.retain(|_, pending| pending.key() != key);
        let id = self.allocate_image_id();
        self.use_clock = self.use_clock.wrapping_add(1);
        if let Some(previous) = self.images.remove(&key) {
            self.remove_scaled_image(previous.id);
            if let Some(pixels) = previous.pixels {
                self.source_image_bytes = self
                    .source_image_bytes
                    .saturating_sub(pixels.retained_bytes());
            }
        }
        self.source_image_bytes += pixels.retained_bytes();
        self.images.insert(
            key,
            CachedImage {
                id,
                request,
                dimensions: Some((pixels.width(), pixels.height())),
                intrinsic: Some((pixels.width() as f32, pixels.height() as f32)),
                pixels: Some(Arc::new(pixels)),
                last_source_use: self.use_clock,
                metadata_request: RequestState::Unknown,
                pixels_request: RequestState::Unknown,
            },
        );
        self.evict_source_images();
        true
    }

    /// Imported intrinsic dimensions let sized images request visible pixels
    /// without fetching metadata for every image in the document first.
    /// A hint never replaces dimensions already supplied by the host.
    pub fn hint_dimensions(&mut self, request: ImageRequest, width: u32, height: u32) -> bool {
        if !valid_dimensions(width, height, self.svg.options.max_image_pixels) {
            return false;
        }
        let id = self.allocate_image_id();
        let image = self
            .images
            .entry(request.key())
            .or_insert_with(|| CachedImage::unknown(id, request));
        image.dimensions.get_or_insert((width, height));
        true
    }

    pub(crate) fn register_intrinsic_metadata(
        &mut self,
        request: ImageRequest,
        width: f32,
        height: f32,
    ) -> bool {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return false;
        }
        let key = request.key();
        let intrinsic = self
            .svg
            .records
            .get(&key)
            .map(|r| r.intrinsic)
            .unwrap_or((width, height));
        let id = self.allocate_image_id();
        let image = self
            .images
            .entry(key)
            .or_insert_with(|| CachedImage::unknown(id, request));
        image.intrinsic = Some(intrinsic);
        image.dimensions = Some((intrinsic.0.ceil() as u32, intrinsic.1.ceil() as u32));
        image.metadata_request = RequestState::Unknown;
        true
    }

    pub fn provide_metadata(&mut self, request: ImageRequest, width: u32, height: u32) -> bool {
        if !valid_dimensions(width, height, self.svg.options.max_image_pixels) {
            return false;
        }
        let key = request.key();
        let id = self.allocate_image_id();
        let image = self
            .images
            .entry(key.clone())
            .or_insert_with(|| CachedImage::unknown(id, request));
        image.dimensions = Some((width, height));
        image.intrinsic = Some(
            self.svg
                .records
                .get(&key)
                .map(|r| r.intrinsic)
                .unwrap_or((width as f32, height as f32)),
        );
        image.metadata_request = RequestState::Unknown;
        true
    }

    /// Returns whether accepting the pixels supplied previously unknown intrinsic dimensions.
    pub fn provide_pixels(
        &mut self,
        request: ImageRequest,
        pixels: impl Into<ImagePixels>,
    ) -> Option<bool> {
        let pixels = pixels.into();
        if !valid_dimensions(
            pixels.width(),
            pixels.height(),
            self.svg.options.max_image_pixels,
        ) {
            return None;
        }
        let pixels = self.charge_pixels(pixels)?;
        let decoded_dimensions = (pixels.width(), pixels.height());
        let key = request.key();
        let id = self.allocate_image_id();
        self.use_clock = self.use_clock.wrapping_add(1);
        let mut image = self
            .images
            .remove(&key)
            .unwrap_or_else(|| CachedImage::unknown(id, request.clone()));
        let dimensions_changed = image.dimensions.is_none();
        if dimensions_changed {
            image.intrinsic = Some((decoded_dimensions.0 as f32, decoded_dimensions.1 as f32));
        }
        image.dimensions.get_or_insert(decoded_dimensions);
        image.request = request.clone();
        image.request.desired_width = None;
        image.request.desired_height = None;
        image.metadata_request = RequestState::Unknown;
        image.pixels_request = RequestState::Unknown;
        let pixels = Arc::new(pixels);
        let sized_response = request.desired_width.is_some() && request.desired_height.is_some();
        if sized_response {
            if self
                .cache_scaled(
                    (image.id, decoded_dimensions.0, decoded_dimensions.1),
                    pixels.clone(),
                )
                .is_none()
            {
                self.images.insert(key, image);
                return None;
            }
            self.variant_aliases.put(
                (
                    image.id,
                    request.desired_width.unwrap(),
                    request.desired_height.unwrap(),
                ),
                decoded_dimensions,
            );
            while self.variant_aliases.len() > self.svg.options.max_variant_aliases {
                self.variant_aliases.pop_lru();
            }
        } else {
            // A new source replaces this resource's variants only. Display-sized
            // replies above retain the resource identity, its other sizes, and
            // every other image on the page.
            self.remove_scaled_image(image.id);
            if let Some(previous) = image.pixels.take() {
                self.source_image_bytes = self
                    .source_image_bytes
                    .saturating_sub(previous.retained_bytes());
            }
            image.id = id;
            self.source_image_bytes += pixels.retained_bytes();
            image.last_source_use = self.use_clock;
            image.pixels = Some(pixels);
        }
        self.images.insert(key, image);
        self.evict_source_images();
        Some(dimensions_changed)
    }

    pub fn fail_metadata(&mut self, request: &ImageRequest) {
        let key = request.key();
        let id = self.allocate_image_id();
        let image = self
            .images
            .entry(key)
            .or_insert_with(|| CachedImage::unknown(id, request.clone()));
        if image.dimensions.is_none() {
            image.metadata_request = RequestState::Failed;
        }
    }

    pub fn fail_pixels(&mut self, request: &ImageRequest) {
        let key = request.key();
        let id = self.allocate_image_id();
        let image = self
            .images
            .entry(key)
            .or_insert_with(|| CachedImage::unknown(id, request.clone()));
        if image.pixels.is_none() {
            image.pixels_request = RequestState::Failed;
        }
    }

    pub(crate) fn pending_retry(&mut self, request: &ImageRequest) {
        let key = request.key();
        self.pending_loads.retain(|_, pending| pending.key() != key);
        self.retry(request);
    }

    pub fn retry(&mut self, request: &ImageRequest) {
        if let Some(record) = self.svg.records.get_mut(&request.key()) {
            record.failure = None;
        }
        if let Some(image) = self.images.get_mut(&request.key()) {
            if image.dimensions.is_none() {
                image.metadata_request = RequestState::Unknown;
            }
            if image.pixels.is_none() {
                image.pixels_request = RequestState::Unknown;
            }
        }
    }

    pub fn measure(&mut self, url: &str, base: Option<&str>) -> Option<ImageMetrics> {
        let request = self.request(url, base);
        let key = request.key();
        if self.svg.records.get(&key).is_some_and(|r| r.metadata_dirty) {
            self.ensure_svg_prepared(&key);
        }

        let id = self.allocate_image_id();
        let image = self
            .images
            .entry(key.clone())
            .or_insert_with(|| CachedImage::unknown(id, request));
        if let Some(record) = self.svg.records.get(&key) {
            return Some(ImageMetrics {
                key,
                width: record.intrinsic.0,
                height: record.intrinsic.1,
            });
        }
        if let Some((width, height)) = image.intrinsic {
            return Some(ImageMetrics { key, width, height });
        }
        if let Some((width, height)) = image.dimensions {
            return Some(ImageMetrics {
                key,
                width: width as f32,
                height: height as f32,
            });
        }
        if image.metadata_request == RequestState::Unknown {
            image.metadata_request = RequestState::Pending;
            self.metadata_requests.push(image.request.clone());
        }
        None
    }

    fn pixels_with_id(
        &mut self,
        key: &str,
        width: u32,
        height: u32,
    ) -> Option<(u64, Arc<ImagePixels>)> {
        let image_id = self.images.get(key)?.id;
        let cache_key = (image_id, width, height);
        if let Some(pixels) = self.scaled_images.get(&cache_key) {
            return Some((image_id, Arc::clone(pixels)));
        }

        self.use_clock = self.use_clock.wrapping_add(1);
        let image = self.images.get_mut(key)?;
        if let Some(pixels) = &image.pixels {
            image.last_source_use = self.use_clock;
            return Some((image.id, Arc::clone(pixels)));
        }
        if image.dimensions.is_some() && image.pixels_request == RequestState::Unknown {
            image.pixels_request = RequestState::Pending;
            self.pixel_requests
                .push(image.request.for_pixels(width, height));
        }
        None
    }

    /// Best retained variant without creating a zoom-sized allocation.
    pub(crate) fn media_pixels(&mut self, key: &str) -> Option<Arc<ImagePixels>> {
        let image = self.images.get_mut(key)?;
        self.use_clock = self.use_clock.wrapping_add(1);
        image.last_source_use = self.use_clock;
        let id = image.id;
        let mut best = image.pixels.clone();
        for ((resource, _, _), pixels) in self.scaled_images.iter() {
            if *resource == id
                && best.as_ref().is_none_or(|old| {
                    pixels.width() as u64 * pixels.height() as u64
                        > old.width() as u64 * old.height() as u64
                })
            {
                best = Some(Arc::clone(pixels));
            }
        }
        best
    }

    #[cfg(test)]
    pub fn pixels(&mut self, key: &str) -> Option<Arc<ImagePixels>> {
        let dimensions = self.images.get(key)?.dimensions?;
        self.pixels_with_id(key, dimensions.0, dimensions.1)
            .map(|(_, pixels)| pixels)
    }

    pub fn scaled_pixels(
        &mut self,
        key: &str,
        width: u32,
        height: u32,
    ) -> Option<Arc<ImagePixels>> {
        let max_pixels = (self.svg.options.raster_variant_bytes / 4) as u64;
        if width == 0 || height == 0 || self.svg.options.max_raster_axis == 0 || max_pixels == 0 {
            return None;
        }
        let ratio = (self.svg.options.max_raster_axis as f64 / width.max(height) as f64)
            .min(1.0)
            .min((max_pixels as f64 / (width as f64 * height as f64)).sqrt());
        let mut width = (width as f64 * ratio).floor().max(1.0) as u32;
        let mut height = (height as f64 * ratio).floor().max(1.0) as u32;
        if u64::from(width) * u64::from(height) > max_pixels {
            if width >= height {
                width = (max_pixels / u64::from(height)).max(1) as u32;
            } else {
                height = (max_pixels / u64::from(width)).max(1) as u32;
            }
        }
        let image_id = self.images.get(key)?.id;
        if let Some(&(w, h)) = self.variant_aliases.get(&(image_id, width, height))
            && let Some(pixels) = self.scaled_images.get(&(image_id, w, h))
        {
            return Some(pixels.clone());
        }
        if self
            .svg
            .records
            .get(key)
            .is_some_and(|r| r.source.len() > 0 || r.prepared.is_some())
        {
            return self.svg_pixels(key, width, height);
        }
        if !valid_dimensions(width, height, self.svg.options.max_image_pixels) {
            return None;
        }
        let (image_id, pixels) = self.pixels_with_id(key, width, height)?;
        if pixels.width() == width && pixels.height() == height {
            let cache_key = (image_id, width, height);
            if !self.scaled_images.contains(&cache_key)
                && self
                    .images
                    .get(key)
                    .is_some_and(|image| image.pixels.is_none())
            {
                self.cache_scaled(cache_key, Arc::clone(&pixels));
            }
            return Some(pixels);
        }

        let cache_key = (image_id, width, height);
        // Lanczos uses a source-width float intermediate. Bound it before
        // invoking the resizer; otherwise paint the native source in tiles.
        let scratch = (pixels.width() as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(16))
            .and_then(|n| n.checked_add(pixels.retained_bytes()));
        let scratch = scratch.and_then(|n| self.context.scratch.reserve(n));
        let Some(_scratch) = scratch else {
            return Some(pixels);
        };
        let bytes = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        let lease = self.pixel_lease(bytes)?;
        let mut scaled = ImagePixels::from(pixels.resized_rgba(width, height));
        scaled.lease = Some(lease);
        self.cache_scaled(cache_key, Arc::new(scaled))
    }

    pub fn take_metadata_requests(&mut self) -> Vec<ImageRequest> {
        std::mem::take(&mut self.metadata_requests)
            .into_iter()
            .map(|request| self.issue_load(request))
            .collect()
    }

    pub fn take_pixel_requests(&mut self) -> Vec<ImageRequest> {
        std::mem::take(&mut self.pixel_requests)
            .into_iter()
            .map(|request| self.issue_load(request))
            .collect()
    }
}

fn valid_dimensions(width: u32, height: u32, max_pixels: u64) -> bool {
    width != 0 && height != 0 && u64::from(width) * u64::from(height) <= max_pixels
}

fn resource_key(url: &str, base: Option<&str>) -> String {
    let base = base.unwrap_or_default();
    format!("\0resource:{}:{base}{url}", base.len())
}

#[cfg(test)]
mod tests {
    fn unticketed(mut requests: Vec<super::ImageRequest>) -> Vec<super::ImageRequest> {
        for request in &mut requests {
            request.load_id = None;
        }
        requests
    }
    use super::*;

    fn request(base: &str) -> ImageRequest {
        ImageRequest::new("images/diagram.png", Some(base.to_owned()))
    }

    #[test]
    fn metadata_and_pixels_are_requested_in_two_phases() {
        let mut cache = ImageCache::default();
        let request = request("https://example.com/docs/");
        assert!(
            cache
                .measure(&request.url, request.resource_base.as_deref())
                .is_none()
        );
        assert_eq!(
            unticketed(cache.take_metadata_requests()),
            vec![request.clone()]
        );
        assert!(
            cache
                .measure(&request.url, request.resource_base.as_deref())
                .is_none()
        );
        assert!(unticketed(cache.take_metadata_requests()).is_empty());

        assert!(cache.provide_metadata(request.clone(), 3, 2));
        let metrics = cache
            .measure(&request.url, request.resource_base.as_deref())
            .expect("metadata is available");
        assert_eq!((metrics.width, metrics.height), (3.0, 2.0));
        assert!(cache.pixels(&metrics.key).is_none());
        let pixel_request = request.for_pixels(3, 2);
        assert_eq!(
            unticketed(cache.take_pixel_requests()),
            vec![pixel_request.clone()]
        );
        assert!(cache.pixels(&metrics.key).is_none());
        assert!(unticketed(cache.take_pixel_requests()).is_empty());

        assert_eq!(
            cache.provide_pixels(
                pixel_request,
                RgbaImage::from_pixel(3, 2, image::Rgba([1, 2, 3, 255]))
            ),
            Some(false)
        );
        assert_eq!(
            cache.pixels(&metrics.key).unwrap().pixels()[..4],
            [1, 2, 3, 255]
        );
    }

    #[test]
    fn registered_images_are_resolved_by_url_and_resource_base() {
        let mut cache = ImageCache::default();
        let request = request("https://example.com/docs/");
        assert!(cache.register(
            request.clone(),
            RgbaImage::from_pixel(3, 2, image::Rgba([1, 2, 3, 255])),
        ));
        let metrics = cache
            .measure(&request.url, request.resource_base.as_deref())
            .expect("registered image is available");
        assert_eq!((metrics.width, metrics.height), (3.0, 2.0));
        assert!(
            cache
                .measure("images/diagram.png", Some("https://example.com/other/"))
                .is_none()
        );
    }

    #[test]
    fn scaled_pixels_are_reused_and_invalidated_with_the_source() {
        let mut cache = ImageCache::default();
        let request = request("https://example.com/docs/");
        assert!(cache.register(
            request.clone(),
            RgbaImage::from_pixel(4, 2, image::Rgba([1, 2, 3, 255])),
        ));
        let key = cache
            .measure(&request.url, request.resource_base.as_deref())
            .unwrap()
            .key;

        let first = cache.scaled_pixels(&key, 2, 1).unwrap();
        let second = cache.scaled_pixels(&key, 2, 1).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(first.resource_id(), second.resource_id());
        assert_eq!(cache.scaled_images.len(), 1);

        assert_eq!(
            cache.provide_pixels(
                request,
                RgbaImage::from_pixel(4, 2, image::Rgba([9, 8, 7, 255])),
            ),
            Some(false),
        );
        assert!(cache.scaled_images.is_empty());
        let replacement = cache.scaled_pixels(&key, 2, 1).unwrap();
        assert!(!Arc::ptr_eq(&first, &replacement));
        assert_ne!(first.resource_id(), replacement.resource_id());
        assert_eq!(&replacement.pixels()[..4], &[9, 8, 7, 255]);
    }

    #[test]
    fn sized_pixels_preserve_intrinsic_dimensions_and_avoid_a_source_copy() {
        let mut cache = ImageCache::default();
        let request = request("https://example.com/docs/");
        assert!(cache.provide_metadata(request.clone(), 4_000, 2_000));
        let key = cache
            .measure(&request.url, request.resource_base.as_deref())
            .unwrap()
            .key;
        assert!(cache.scaled_pixels(&key, 800, 400).is_none());
        let pixel_request = unticketed(cache.take_pixel_requests()).pop().unwrap();
        assert_eq!(
            (pixel_request.desired_width, pixel_request.desired_height),
            (Some(800), Some(400))
        );
        assert_eq!(
            cache.provide_pixels(
                pixel_request,
                RgbaImage::from_pixel(800, 400, image::Rgba([1, 2, 3, 255])),
            ),
            Some(false),
        );
        assert_eq!(cache.images[&key].dimensions, Some((4_000, 2_000)));
        assert_eq!(cache.source_image_bytes, 0);
        assert_eq!(cache.scaled_image_bytes, 800 * 400 * 4);
        assert!(cache.scaled_pixels(&key, 800, 400).is_some());
        assert!(unticketed(cache.take_pixel_requests()).is_empty());
    }

    #[test]
    fn multiple_sized_images_and_variants_do_not_evict_each_other() {
        let mut cache = ImageCache::default();
        let a = ImageRequest::new("a.png", None);
        let b = ImageRequest::new("b.png", None);
        assert!(cache.provide_metadata(a.clone(), 100, 100));
        assert!(cache.provide_metadata(b.clone(), 100, 100));
        for (request, size) in [(&a, 20), (&b, 30), (&a, 40)] {
            assert!(cache.scaled_pixels(&request.key(), size, size).is_none());
            let pending = unticketed(cache.take_pixel_requests()).pop().unwrap();
            assert_eq!(
                cache.provide_pixels(pending, RgbaImage::new(size, size)),
                Some(false)
            );
        }
        for _ in 0..3 {
            for (request, size) in [(&a, 20), (&b, 30), (&a, 40)] {
                assert!(cache.scaled_pixels(&request.key(), size, size).is_some());
            }
            assert!(unticketed(cache.take_pixel_requests()).is_empty());
        }
        assert_eq!(cache.scaled_image_bytes, (20 * 20 + 30 * 30 + 40 * 40) * 4);
        assert!(cache.register(a.clone(), RgbaImage::new(100, 100)));
        assert!(cache.scaled_pixels(&b.key(), 30, 30).is_some());
        assert!(unticketed(cache.take_pixel_requests()).is_empty());
        assert_eq!(cache.scaled_images.len(), 1);
        let source_variant = cache.scaled_pixels(&a.key(), 50, 50).unwrap();
        assert_eq!(
            cache.provide_pixels(a.for_pixels(60, 60), RgbaImage::new(60, 60)),
            Some(false)
        );
        assert_eq!(cache.source_image_bytes, 100 * 100 * 4);
        assert!(Arc::ptr_eq(
            &source_variant,
            &cache.scaled_pixels(&a.key(), 50, 50).unwrap()
        ));
        assert!(cache.scaled_pixels(&b.key(), 30, 30).is_some());
    }

    #[test]
    fn sized_host_pixels_retain_shared_padded_bgra_backing_without_repacking() {
        let mut cache = ImageCache::default();
        let request = request("https://example.com/docs/");
        assert!(cache.provide_metadata(request.clone(), 2, 2));
        let key = cache
            .measure(&request.url, request.resource_base.as_deref())
            .unwrap()
            .key;
        assert!(cache.scaled_pixels(&key, 2, 2).is_none());
        let pixel_request = unticketed(cache.take_pixel_requests()).pop().unwrap();

        let backing: Arc<[u8]> = Arc::from([
            30, 20, 10, 255, 60, 50, 40, 255, 0xaa, 0xaa, 0xaa, 0xaa, 90, 80, 70, 255, 120, 110,
            100, 255,
        ]);
        let backing_address = backing.as_ptr();
        let pixels =
            ImagePixels::from_backing(2, 2, 12, PixelFormat::Bgra8888, Arc::clone(&backing))
                .unwrap();
        assert_eq!(cache.provide_pixels(pixel_request, pixels), Some(false));

        let retained = cache.scaled_pixels(&key, 2, 2).unwrap();
        assert_eq!(retained.pixels().as_ptr(), backing_address);
        assert_eq!(retained.stride(), 12);
        assert_eq!(retained.format(), PixelFormat::Bgra8888);
        assert_eq!(cache.scaled_image_bytes, backing.len());
    }

    #[test]
    fn source_and_scaled_caches_are_byte_bounded_and_trimmable() {
        let mut cache = ImageCache::default();
        for index in 0..6 {
            assert!(cache.register(
                ImageRequest::new(format!("{index}.png"), None),
                RgbaImage::new(1_024, 1_024),
            ));
        }
        assert!(cache.source_image_bytes <= cache.svg.options.source_pixel_bytes);
        cache.trim();
        assert_eq!(cache.source_image_bytes, 0);
        assert_eq!(cache.scaled_image_bytes, 0);
    }

    #[test]
    fn failed_requests_can_be_retried() {
        let mut cache = ImageCache::default();
        let request = request("https://example.com/docs/");
        cache.measure(&request.url, request.resource_base.as_deref());
        unticketed(cache.take_metadata_requests());
        cache.fail_metadata(&request);
        cache.measure(&request.url, request.resource_base.as_deref());
        assert!(unticketed(cache.take_metadata_requests()).is_empty());
        cache.retry(&request);
        cache.measure(&request.url, request.resource_base.as_deref());
        assert_eq!(unticketed(cache.take_metadata_requests()), vec![request]);
    }

    #[test]
    fn rejects_empty_registered_images() {
        assert!(
            !ImageCache::default()
                .register(ImageRequest::new("empty.png", None), RgbaImage::new(0, 1))
        );
    }

    #[test]
    fn local_references_are_host_requests_and_never_replace_registered_pixels() {
        let base = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
        let path = format!("{base}/images/landscape.png");
        for request in [
            ImageRequest::new("images/landscape.png", Some(base.into())),
            ImageRequest::new(path.clone(), None),
            ImageRequest::new(format!("file://{path}"), None),
        ] {
            let mut cache = ImageCache::default();
            assert!(
                cache
                    .measure(&request.url, request.resource_base.as_deref())
                    .is_none()
            );
            assert_eq!(
                unticketed(cache.take_metadata_requests()),
                vec![request.clone()]
            );
            assert!(cache.register(
                request.clone(),
                RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]))
            ));
            let measured = cache
                .measure(&request.url, request.resource_base.as_deref())
                .unwrap();
            assert_eq!((measured.width, measured.height), (4.0, 4.0));
            assert_eq!(
                &cache.pixels(&measured.key).unwrap().pixels()[..4],
                &[1, 2, 3, 255]
            );
            assert!(unticketed(cache.take_metadata_requests()).is_empty());
        }
    }
}
