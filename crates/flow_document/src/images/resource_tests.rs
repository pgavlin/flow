use super::*;
use crate::{
    formats::markdown,
    render::Renderer,
    settings::{RenderSettings, Settings},
    viewer::{DocumentViewer, ViewerEffect},
};
const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10.5" height="5.25"><rect width="10.5" height="5.25" fill="red"/></svg>"#;
fn document() -> crate::model::flow::FlowDocument {
    markdown::parse("![sample](image.svg)", Default::default())
        .unwrap()
        .document
}
fn request(viewer: &mut DocumentViewer) -> ImageRequest {
    viewer
        .take_effects()
        .into_iter()
        .find_map(|e| match e {
            ViewerEffect::RequestImageMetadata(r) | ViewerEffect::RequestImagePixels(r) => Some(r),
            _ => None,
        })
        .expect("image load")
}
#[test]
fn direct_responses_are_single_use_and_document_generation_checked() {
    let mut viewer = DocumentViewer::new("first", Settings::default());
    viewer.replace_document(Ok(document()));
    let old = request(&mut viewer);
    viewer.replace_document(Ok(document()));
    let current = request(&mut viewer);
    assert_ne!(old, current);
    assert!(!viewer.provide_image_bytes(old, SVG.as_bytes()));
    assert!(viewer.provide_image_bytes(current.clone(), SVG.as_bytes()));
    assert!(!viewer.provide_image_bytes(current, SVG.as_bytes()));
    assert_eq!(
        viewer.image_intrinsic_size(&ImageRequest::new("image.svg", None)),
        Some((10.5, 5.25))
    );
}
#[test]
fn canceled_retry_namespace_and_trim_tickets_never_revalidate() {
    let mut viewer = DocumentViewer::new("first", Settings::default());
    viewer.replace_document(Ok(document()));
    let old = request(&mut viewer);
    viewer.retry_image(&old);
    let retry = request(&mut viewer);
    assert!(!viewer.provide_image_bytes(old, SVG.as_bytes()));
    viewer.set_resource_namespace(Some("new".into()));
    assert!(!viewer.provide_image_bytes(retry, SVG.as_bytes()));
    viewer.replace_document(Ok(document()));
    let old = request(&mut viewer);
    viewer.trim_image_cache();
    assert!(!viewer.provide_image_bytes(old, SVG.as_bytes()));
}
#[test]
fn generated_svg_is_document_bound_and_survives_trimming_without_loads() {
    let document = document();
    let resource = document.resources().next().unwrap().0;
    let mut renderer = Renderer::new(RenderSettings::default());
    renderer.register_svg(&document, resource, SVG).unwrap();
    let layout = renderer.prepare_layout(&document, 400.0);
    assert_eq!(layout.blocks[0].atomic_objects[0].width, 10.5);
    assert_eq!(layout.blocks[0].atomic_objects[0].height, 5.25);
    assert!(renderer.take_image_metadata_requests().is_empty());
    renderer.trim_image_cache();
    renderer.render_full_document(&document, 1.0).unwrap();
    assert!(renderer.take_image_metadata_requests().is_empty());
    assert!(renderer.take_image_pixel_requests().is_empty());
    let other = self::document();
    renderer.prepare_layout(&other, 400.0);
    assert_eq!(renderer.take_image_metadata_requests().len(), 1);
    renderer.render_full_document(&document, 1.0).unwrap();
    assert!(renderer.take_image_metadata_requests().is_empty());
}
#[test]
fn viewer_generated_registration_suppresses_already_queued_acquisition() {
    let mut viewer = DocumentViewer::new("generated", Settings::default());
    let doc = document();
    let resource = doc.resources().next().unwrap().0;
    viewer.replace_document(Ok(doc));
    viewer.register_svg(resource, SVG).unwrap();
    assert!(!viewer.take_effects().iter().any(|e| matches!(
        e,
        ViewerEffect::RequestImageMetadata(_) | ViewerEffect::RequestImagePixels(_)
    )));
}
#[test]
fn effective_raster_variants_reuse_the_capped_allocation_and_fractional_metadata() {
    let mut cache = ImageCache::default();
    let mut options = ImageResourceOptions::default();
    options.svg.max_raster_axis = 64;
    cache.set_resource_options(options).unwrap();
    let r = cache.request("image.svg", None);
    cache
        .register_svg_source(r.clone(), Arc::from(SVG), false)
        .unwrap();
    let first = cache.scaled_pixels(&r.key(), 1000, 500).unwrap();
    let second = cache.scaled_pixels(&r.key(), 2000, 1000).unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!((first.width(), first.height()), (64, 32));
    assert_eq!(
        cache
            .measure("image.svg", None)
            .map(|m| (m.width, m.height)),
        Some((10.5, 5.25))
    );
    cache.trim();
    assert_eq!(
        cache
            .measure("image.svg", None)
            .map(|m| (m.width, m.height)),
        Some((10.5, 5.25))
    );
    assert!(cache.scaled_pixels(&r.key(), 64, 32).is_none());
    assert_eq!(cache.take_pixel_requests().len(), 1);
}
#[test]
fn source_and_preparation_budgets_evict_only_reacquirable_sources() {
    let mut cache = ImageCache::default();
    let options = ImageResourceOptions {
        max_svg_sources: 1,
        max_prepared_svgs: 1,
        ..Default::default()
    };
    cache.set_resource_options(options).unwrap();
    cache
        .register_svg_source(ImageRequest::new("generated", None), Arc::from(SVG), true)
        .unwrap();
    assert!(
        cache
            .register_svg_source(ImageRequest::new("external", None), Arc::from(SVG), false)
            .is_err()
    );
    cache.trim();
    assert!(
        cache
            .svg
            .records
            .contains_key(&ImageRequest::new("generated", None).key())
    );
    assert!(cache.svg.records.values().all(|r| !r.prepared.is_some()));
}
#[test]
fn encoded_registration_is_shared_with_headless_rendering() {
    let mut renderer = Renderer::new(RenderSettings::default());
    renderer
        .register_image_source("image.svg", None, EncodedImage(Arc::from(SVG.as_bytes())))
        .unwrap();
    let doc = document();
    renderer.render_full_document(&doc, 2.0).unwrap();
    assert_eq!(
        renderer.media_dimensions(&ImageRequest::new("image.svg", None)),
        Some((10.5, 5.25))
    );
    assert!(renderer.take_image_metadata_requests().is_empty());
    assert!(renderer.take_image_pixel_requests().is_empty());
}

#[test]
fn pinned_pixels_remain_charged_after_cache_eviction() {
    let options = ImageResourceOptions {
        source_pixel_bytes: 0,
        raster_variant_bytes: 64,
        pinned_pixel_bytes: 0,
        ..Default::default()
    };
    let context = ImageResourceContext::new(options).unwrap();
    let mut first = ImageCache::default();
    first.set_resource_context(context.clone()).unwrap();
    let mut second = ImageCache::default();
    second.set_resource_context(context).unwrap();
    let r = ImageRequest::new("first.svg", None);
    let other = ImageRequest::new("second.svg", None);
    first
        .register_svg_source(r.clone(), Arc::from(SVG), false)
        .unwrap();
    second
        .register_svg_source(other.clone(), Arc::from(SVG), false)
        .unwrap();
    let a = first.scaled_pixels(&r.key(), 4, 2).unwrap();
    let b = second.scaled_pixels(&other.key(), 4, 2).unwrap();
    assert_eq!(first.resource_stats().live_pixel_bytes, 64);
    first.trim();
    second.clear_scaled_images();
    assert_eq!(second.resource_stats().live_pixel_bytes, 64);
    assert!(second.scaled_pixels(&other.key(), 8, 4).is_none());
    drop(a);
    drop(b);
    assert_eq!(second.resource_stats().live_pixel_bytes, 0);
    assert!(second.scaled_pixels(&other.key(), 8, 4).is_some());
}

#[test]
fn shared_context_evicts_external_sources_and_preparations_across_owners() {
    let options = ImageResourceOptions {
        max_svg_sources: 1,
        max_prepared_svgs: 1,
        ..Default::default()
    };
    let context = ImageResourceContext::new(options).unwrap();
    let mut first = ImageCache::default();
    first.set_resource_context(context.clone()).unwrap();
    let mut second = ImageCache::default();
    second.set_resource_context(context.clone()).unwrap();
    let a = ImageRequest::new("first.svg", None);
    let b = ImageRequest::new("second.svg", None);
    first
        .register_svg_source(a.clone(), Arc::from(SVG), false)
        .unwrap();
    second
        .register_svg_source(b.clone(), Arc::from(SVG), false)
        .unwrap();
    assert!(!first.has_svg(&a));
    assert!(second.has_svg(&b));
    assert_eq!(context.sources.used.load(Ordering::Relaxed), 1);
    assert_eq!(context.preparations.used.load(Ordering::Relaxed), 1);
    assert!(first.scaled_pixels(&a.key(), 20, 10).is_none());
    assert_eq!(first.take_pixel_requests().len(), 1);
}

#[test]
fn font_changes_reprepare_retained_source_without_acquisition() {
    let mut renderer = Renderer::new(RenderSettings::default());
    let charter =
        crate::text::FontResource::from_bytes(Arc::from(crate::test_fonts::fixture("charter.ttf")));
    let mono = crate::text::FontResource::from_bytes(Arc::from(crate::test_fonts::fixture(
        "fira-code.ttf",
    )));
    assert!(renderer.set_font_resources(vec![charter]));
    let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="30"><text x="1" y="20">Hello</text></svg>"#;
    renderer
        .register_image_source(
            "image.svg",
            None,
            EncodedImage(Arc::from(source.as_bytes())),
        )
        .unwrap();
    let doc = document();
    let first = renderer.render_full_document(&doc, 1.0).unwrap();
    assert!(renderer.set_font_resources(vec![mono]));
    let second = renderer.render_full_document(&doc, 1.0).unwrap();
    assert_ne!(first.pixels(), second.pixels());
    assert!(renderer.take_image_metadata_requests().is_empty());
    assert!(renderer.take_image_pixel_requests().is_empty());
    assert_eq!(
        renderer.media_dimensions(&ImageRequest::new("image.svg", None)),
        Some((120.0, 30.0))
    );
}

#[test]
fn capped_fractional_svg_paints_in_both_headless_modes() {
    let mut renderer = Renderer::new(RenderSettings::default());
    let mut options = ImageResourceOptions::default();
    options.svg.max_raster_axis = 2;
    renderer.set_image_resource_options(options).unwrap();
    renderer
        .register_image_source("image.svg", None, EncodedImage(Arc::from(SVG.as_bytes())))
        .unwrap();
    let doc = document();
    let before = renderer.prepare_layout(&doc, 400.0);
    let continuous = renderer.render_full_document(&doc, 1.0).unwrap();
    assert!(continuous.pixels().chunks_exact(4).any(|p| p[0] != p[2]));
    let page = renderer
        .render_page(
            &doc,
            (400, 240),
            0,
            None,
            1.0,
            crate::render::InteractionState::default(),
        )
        .unwrap();
    assert!(page.surface.pixels().chunks_exact(4).any(|p| p[0] != p[2]));
    let after = renderer.prepare_layout(&doc, 400.0);
    assert_eq!(
        before.blocks[0].atomic_objects[0].width,
        after.blocks[0].atomic_objects[0].width
    );
    assert!(renderer.image_resource_stats().live_pixel_bytes <= 8);
}

#[test]
fn capped_host_variant_is_not_a_source_replacement_or_a_reload_loop() {
    let mut cache = ImageCache::default();
    let r = ImageRequest::new("image.png", None);
    cache.provide_metadata(r.clone(), 1000, 500);
    let key = r.key();
    let generation = cache.images[&key].id;
    assert!(cache.scaled_pixels(&key, 1000, 500).is_none());
    let request = cache.take_pixel_requests().pop().unwrap();
    assert_eq!(
        cache.provide_pixels(
            request,
            ImagePixels::from_rgba(16, 8, vec![255; 16 * 8 * 4]).unwrap()
        ),
        Some(false)
    );
    assert_eq!(cache.images[&key].id, generation);
    for _ in 0..3 {
        assert_eq!(cache.scaled_pixels(&key, 1000, 500).unwrap().width(), 16);
        assert!(cache.take_pixel_requests().is_empty());
    }
}

#[test]
fn suspended_document_does_not_revalidate_its_old_tickets() {
    let mut viewer = DocumentViewer::new("first", Settings::default());
    viewer.replace_document(Ok(document()));
    let old = request(&mut viewer);
    let saved = viewer.suspend_with_document("second", document());
    let second = request(&mut viewer);
    viewer.activate_session(saved);
    let restored = request(&mut viewer);
    assert!(!viewer.provide_image_bytes(old, SVG.as_bytes()));
    assert!(!viewer.provide_image_bytes(second, SVG.as_bytes()));
    assert!(viewer.provide_image_bytes(restored, SVG.as_bytes()));
}

#[test]
fn rejected_source_rolls_back_reservations() {
    let mut cache = ImageCache::default();
    let source = r#"<svg xmlns="http://www.w3.org/2000/svg"><script/></svg>"#;
    assert!(
        cache
            .register_svg_source(ImageRequest::new("unsafe", None), Arc::from(source), false)
            .is_err()
    );
    assert_eq!(cache.context.sources.used.load(Ordering::Relaxed), 0);
    assert_eq!(cache.context.source_bytes.used.load(Ordering::Relaxed), 0);
    assert_eq!(cache.context.preparations.used.load(Ordering::Relaxed), 0);
}

#[test]
fn capped_painting_clips_in_translated_paint_targets() {
    use crate::pixels::{PaintTarget, PixelBuffer, test_support::RecordingPaintTarget};
    let pixels = ImagePixels::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).unwrap();
    let mut direct = PixelBuffer::new(32, 32, [255; 3]).unwrap();
    let mut recorded = RecordingPaintTarget::new(32, 32).unwrap();
    recorded.clear([255; 3]);
    {
        let mut surface = direct.surface_mut();
        surface.push_viewport((8, 8), 16, 16);
        crate::render::paint_image(
            &mut surface,
            &pixels,
            (-4, -4),
            (32, 32),
            &ImageResourceContext::new(ImageResourceOptions::default()).unwrap(),
        );
    }
    recorded.push_viewport((8, 8), 16, 16);
    let mut options = ImageResourceOptions::default();
    options.svg.max_intermediate_bytes = 0;
    let context = ImageResourceContext::new(options).unwrap();
    crate::render::paint_image(&mut recorded, &pixels, (-4, -4), (32, 32), &context);
    assert_eq!(context.scratch.used.load(Ordering::Relaxed), 0);
    assert_eq!(direct.pixels(), recorded.buffer.pixels());
    assert_eq!(&direct.pixels()[..3], &[255; 3]);
    assert_ne!(&direct.pixels()[(8 * 32 + 8) * 4..][..3], &[255; 3]);
}

#[test]
fn evicted_preparation_is_not_rebuilt_for_metadata_or_cached_rasters() {
    let mut cache = ImageCache::default();
    let mut options = ImageResourceOptions::default();
    options.svg.max_raster_axis = 8;
    cache.set_resource_options(options).unwrap();
    let r = ImageRequest::new("image.svg", None);
    let key = r.key();
    cache
        .register_svg_source(r.clone(), Arc::from(SVG), false)
        .unwrap();
    let pixels = cache.scaled_pixels(&key, 800, 400).unwrap();
    cache.svg.records[&key].prepared.0.lock().unwrap().take();
    assert_eq!(cache.context.preparations.used.load(Ordering::Relaxed), 0);
    assert_eq!(cache.intrinsic_size(&r), Some((10.5, 5.25)));
    assert_eq!(cache.measure("image.svg", None).unwrap().width, 10.5);
    let same = cache.scaled_pixels(&key, 800, 400).unwrap();
    assert!(Arc::ptr_eq(&pixels.data, &same.data));
    assert!(cache.svg.records[&key].prepared.0.lock().unwrap().is_none());
    assert!(cache.take_metadata_requests().is_empty());
    assert!(cache.take_pixel_requests().is_empty());
}

#[test]
fn authoritative_intrinsic_update_preserves_lightbox_zoom_and_center() {
    let mut transform =
        crate::media_transform::MediaTransform::new((100.0, 100.0), (400.0, 300.0)).unwrap();
    transform.zoom_by(2.0, (200.0, 150.0));
    transform.pan_by((100.0, 50.0));
    let old = transform.rect();
    let u = (200.0 - old.0) / old.2;
    let v = (150.0 - old.1) / old.3;
    transform.set_intrinsic((200.0, 100.0));
    let new = transform.rect();
    assert_eq!(transform.zoom(), 2.0);
    assert!((u - (200.0 - new.0) / new.2).abs() < 0.0001);
    assert!((v - (150.0 - new.1) / new.3).abs() < 0.0001);
}
