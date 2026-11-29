use super::*;
use crate::{lightbox::OverlayKey, pixels::PixelBuffer};

fn setup(linked: bool, mode: ReadingMode) -> (DocumentViewer, PixelBuffer, (f32, f32)) {
    let mut v = DocumentViewer::new("media", Settings::default());
    let source = if linked {
        "[![sample](image.png)](https://example.org/)"
    } else {
        "![sample](image.png)"
    };
    v.replace_document(Ok(crate::formats::markdown::parse(
        source,
        Default::default(),
    )
    .unwrap()
    .document));
    v.register_image("image.png", None, 100, 80, [255, 0, 0, 255].repeat(8000));
    v.set_reading_mode(mode);
    let mut surface = PixelBuffer::new(480, 320, [255, 255, 255]).unwrap();
    v.render_into(&mut surface.surface_mut(), 480, 320, 1.0)
        .unwrap();
    let point = (0..320)
        .step_by(4)
        .find_map(|y| {
            (0..480).step_by(4).find_map(|x| {
                v.image_node_at(x as f32, y as f32)
                    .map(|_| (x as f32, y as f32))
            })
        })
        .expect("visible image hit");
    v.take_effects();
    (v, surface, point)
}

#[test]
fn resolution_upgrade_is_bounded_and_failure_retains_pixels() {
    let (mut v, mut surface, p) = setup(false, ReadingMode::Continuous);
    let request = v
        .media_for_node(v.image_node_at(p.0, p.1).unwrap())
        .unwrap()
        .0;
    // Model an intrinsic image for which only a thumbnail is currently resident.
    assert!(v.open_media(request, (10000.0, 8000.0)));
    let transform = v.lightbox().unwrap().transform().rect();
    let upgrade = v
        .take_effects()
        .into_iter()
        .find_map(|e| {
            if let ViewerEffect::RequestImagePixels(r) = e {
                Some(r)
            } else {
                None
            }
        })
        .unwrap();
    assert!(upgrade.desired_width.unwrap() <= 2048);
    assert!(upgrade.desired_height.unwrap() <= 2048);
    v.fail_image_pixels(&upgrade);
    v.render_into(&mut surface.surface_mut(), 480, 320, 1.0)
        .unwrap();
    assert!(v.lightbox.as_ref().unwrap().pixels.is_some());
    assert_eq!(v.lightbox().unwrap().transform().rect(), transform);
    let (w, h) = (
        upgrade.desired_width.unwrap(),
        upgrade.desired_height.unwrap(),
    );
    v.provide_image_pixels(
        upgrade,
        ImagePixels::from_rgba(w, h, [0, 255, 0, 255].repeat((w * h) as usize)).unwrap(),
    );
    v.render_into(&mut surface.surface_mut(), 480, 320, 1.0)
        .unwrap();
    assert_eq!(v.lightbox().unwrap().transform().rect(), transform);
    assert_eq!(
        v.lightbox
            .as_ref()
            .unwrap()
            .pixels
            .as_ref()
            .unwrap()
            .width(),
        w
    );
}

#[test]
fn primary_and_context_activation_are_distinct_in_both_modes() {
    for mode in [ReadingMode::Continuous, ReadingMode::Paginated] {
        let (mut v, mut surface, p) = setup(true, mode);
        assert!(!v.primary_tap(p));
        assert!(v.context_menu(Some(p)));
        assert!(v.has_overlay());
        v.overlay_key(OverlayKey::Activate);
        assert!(v.lightbox().is_some());
        v.render_into(&mut surface.surface_mut(), 480, 320, 1.0)
            .unwrap();
        v.overlay_key(OverlayKey::Escape);
        assert!(!v.has_overlay());
        assert!(
            !v.take_effects()
                .iter()
                .any(|e| matches!(e, ViewerEffect::FollowLink(_)))
        );
        let (mut v, _, p) = setup(false, mode);
        assert!(v.primary_tap(p));
        assert!(v.lightbox().is_some());
    }
}

#[test]
fn modal_chrome_focus_is_contained_and_document_focus_is_restored() {
    let (mut v, mut surface, p) = setup(false, ReadingMode::Continuous);
    v.focus_adjacent(1, false);
    let focus = v.focused.clone();
    assert!(v.activate_focused());
    for _ in 0..5 {
        v.overlay_key(OverlayKey::Tab { reverse: false });
    }
    assert_eq!(v.lightbox.as_ref().unwrap().focus, 1);
    v.overlay_key(OverlayKey::Activate);
    assert!(v.lightbox().unwrap().transform().zoom() > 1.0);
    v.render_into(&mut surface.surface_mut(), 480, 320, 1.0)
        .unwrap();
    v.overlay_key(OverlayKey::Escape);
    assert_eq!(v.focused, focus);
    assert!(v.context_menu(Some(p)));
    v.overlay_key(OverlayKey::Escape);
    assert_eq!(v.focused, focus);
}

#[test]
fn context_menu_cancels_pending_link_and_consumes_navigation() {
    let (mut v, _, p) = setup(true, ReadingMode::Continuous);
    v.pointer_moved(Some(p), Duration::ZERO);
    v.pointer_button(
        PointerButtonInput {
            pressed: true,
            click_count: 1,
        },
        Duration::ZERO,
    );
    v.pointer_button(
        PointerButtonInput {
            pressed: false,
            click_count: 1,
        },
        Duration::ZERO,
    );
    assert!(v.context_menu(Some(p)));
    let position = v.scroll_y;
    v.scroll_by(100.0);
    v.begin_pan(p.0, p.1);
    assert!(v.pan_to(p.0 + 500.0, p.1 + 500.0));
    v.tick(Duration::from_secs(1));
    assert_eq!(v.scroll_y, position);
    assert!(
        !v.take_effects()
            .iter()
            .any(|e| matches!(e, ViewerEffect::FollowLink(_)))
    );
}

#[test]
fn zoom_painting_is_viewport_bounded_and_underlying_pixels_survive() {
    let (mut v, mut surface, p) = setup(false, ReadingMode::Continuous);
    let before = surface.pixels().to_vec();
    v.primary_tap(p);
    v.zoom_media(f32::MAX, (240.0, 160.0));
    v.render_into(&mut surface.surface_mut(), 480, 320, 1.0)
        .unwrap();
    assert_eq!(
        &surface.pixels()[(160 * 480 + 240) * 4..][..3],
        &[0, 0, 255] // PixelBuffer defaults to BGRA.
    );
    v.dismiss_media();
    v.render_into(&mut surface.surface_mut(), 480, 320, 1.0)
        .unwrap();
    assert_eq!(surface.pixels(), before);
}
