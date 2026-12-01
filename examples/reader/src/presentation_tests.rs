use super::*;
use crate::book::Book;
use base64::Engine;
use flow_publication::document::{
    pixels::PixelBuffer,
    settings::{ReadingMode, Settings},
};
#[test]
fn stationary_selection_advances_on_host_deadlines_and_stops_on_release() {
    for mode in [ReadingMode::Continuous, ReadingMode::Paginated] {
        let (_, mut session, mut pixels, _) = setup(false, mode);
        // Locate real text in either layout; margins and centered runs differ.
        let mut found = false;
        'text: for y in (40..200).step_by(4) {
            for x in (40..440).step_by(8) {
                session.pointer_moved(Some((x as f32, y as f32)));
                session.pointer_button(
                    PointerButtonInput {
                        pressed: true,
                        click_count: 2,
                        extend_selection: false,
                    },
                    Duration::ZERO,
                );
                if session.viewer().selection().is_some() {
                    found = true;
                    break 'text;
                }
                session.pointer_button(
                    PointerButtonInput {
                        pressed: false,
                        click_count: 2,
                        extend_selection: false,
                    },
                    Duration::ZERO,
                );
            }
        }
        assert!(found, "fixture needs selectable text");
        session.pointer_moved(Some((90.0, 319.0)));
        assert!(session.selection_deadline(Duration::ZERO).is_some());
        let position = |s: &DemoSession| {
            if mode == ReadingMode::Continuous {
                s.viewer().continuous_scroll_metrics().unwrap().0
            } else {
                s.viewer().paginated_page_metrics().unwrap().0 as f32
            }
        };
        let before = position(&session);
        session.advance_selection(Duration::ZERO);
        let first = position(&session);
        assert!(
            first > before,
            "{mode:?}: {before} -> {first}, selection {:?}",
            session.viewer().selection()
        );
        // Redraws at the same timestamp must not create a busy advancement loop.
        session.advance_selection(Duration::ZERO);
        assert_eq!(position(&session), first);
        session
            .render_into(&mut pixels.surface_mut(), 480, 320, 1.0)
            .unwrap();
        session.advance_selection(Duration::from_millis(400));
        assert!(
            position(&session) > first,
            "stationary selection must keep advancing"
        );
        session.pointer_button(
            PointerButtonInput {
                pressed: false,
                click_count: 1,
                extend_selection: false,
            },
            Duration::from_millis(400),
        );
        assert!(
            session
                .selection_deadline(Duration::from_millis(400))
                .is_none()
        );
        let end = position(&session);
        session.advance_selection(Duration::from_secs(1));
        assert_eq!(position(&session), end);
    }
}

#[test]
fn host_pan_slop_and_axis_lock_do_not_belong_to_the_engine() {
    let (_, mut session, _, _) = setup(false, ReadingMode::Continuous);
    let before = session.viewer().continuous_scroll_metrics().unwrap().0;
    session.begin_pan(240.0, 280.0);
    assert!(!session.pan_to_with_scroll_policy(238.0, 280.0, false));
    assert_eq!(session.pan_axis(), None);
    session.pan_to_with_scroll_policy(160.0, 281.0, false);
    assert_eq!(session.pan_axis(), Some(PanAxis::Horizontal));
    session.pan_to_with_scroll_policy(150.0, 480.0, false);
    assert_eq!(session.pan_axis(), Some(PanAxis::Horizontal));
    assert_eq!(
        session.viewer().continuous_scroll_metrics().unwrap().0,
        before
    );
    session.end_pan();
}

#[test]
fn native_vertical_policy_does_not_also_scroll_the_document() {
    let (_, mut session, _, _) = setup(false, ReadingMode::Continuous);
    let before = session.viewer().continuous_scroll_metrics().unwrap().0;
    session.begin_pan(240.0, 280.0);
    assert!(session.pan_to_with_scroll_policy(240.0, 150.0, true));
    session.end_pan();
    assert_eq!(
        session.viewer().continuous_scroll_metrics().unwrap().0,
        before
    );
    // The native/desktop policy continues to deliver the identical drag.
    session.begin_pan(240.0, 280.0);
    assert!(session.pan_to_with_scroll_policy(240.0, 150.0, false));
    session.end_pan();
    assert!(session.viewer().continuous_scroll_metrics().unwrap().0 > before);
}

fn service(book: &Book, s: &mut DemoSession) {
    for _ in 0..40 {
        let mut work = false;
        for effect in s.take_effects().unwrap() {
            match effect {
                SessionEffect::LoadDocument(r) => {
                    s.provide_document(r.id, book.document(&r).unwrap())
                        .unwrap();
                    work = true;
                }
                SessionEffect::LoadResource(r) => {
                    s.provide_resource(r.id, book.resource(&r).unwrap())
                        .unwrap();
                    work = true;
                }
                SessionEffect::ContinueWork => work = true,
                _ => (),
            }
        }
        if !work {
            return;
        }
    }
    panic!("unbounded work");
}
fn setup(linked: bool, mode: ReadingMode) -> (Book, DemoSession, PixelBuffer, (f32, f32)) {
    let svg=br#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="80"><rect width="100" height="80" fill="red"/></svg>"#;
    let uri = format!(
        "data:image/svg+xml;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(svg)
    );
    let image = format!("![red image]({uri})");
    let image = if linked {
        format!("[{image}](https://example.org/)")
    } else {
        image
    };
    let source = format!(
        "# Heading\n\nPlain words.\n\n{image}\n\n{}",
        "More reading content.\n\n".repeat(30)
    );
    let book = Book::from_bytes("media.md", source.into_bytes(), 1).unwrap();
    let fonts = crate::demo_fonts();
    let mut inner = ReadingSession::new(Settings {
        reading_mode: mode,
        ..Default::default()
    });
    inner.set_background_request_limit(0);
    inner.resize((480, 320));
    for f in &fonts {
        assert!(inner.register_font_resource(f.clone()));
    }
    let handle = inner.register_publication(book.model.clone()).unwrap();
    inner
        .open_target(handle, book.model.start().unwrap())
        .unwrap();
    let mut s = DemoSession::new(inner, &fonts);
    let mut pixels = PixelBuffer::new(480, 320, [255; 3]).unwrap();
    for _ in 0..3 {
        service(&book, &mut s);
        s.render_into(&mut pixels.surface_mut(), 480, 320, 1.0)
            .unwrap();
    }
    let p = (0..320)
        .step_by(2)
        .find_map(|y| {
            (0..480).step_by(2).find_map(|x| {
                s.viewer()
                    .media_target_at(Some((x as f32, y as f32)))
                    .map(|_| (x as f32, y as f32))
            })
        })
        .expect("visible image");
    (book, s, pixels, p)
}
fn open(book: &Book, s: &mut DemoSession, p: (f32, f32), pixels: &mut PixelBuffer) {
    assert!(s.primary_tap_at(p, Duration::ZERO));
    let effects = s.take_effects().unwrap();
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, SessionEffect::Viewer(ViewerEffect::Redraw)))
    );
    assert!(s.view.is_some());
    s.render_into(&mut pixels.surface_mut(), 480, 320, 1.0)
        .unwrap();
    service(book, s);
}
#[test]
fn demo_paints_minimal_chrome_and_uses_a_separate_content_viewport() {
    let (book, mut s, mut pixels, p) = setup(false, ReadingMode::Continuous);
    open(&book, &mut s, p, &mut pixels);
    assert_eq!(
        s.inner
            .media_view(s.view.unwrap())
            .unwrap()
            .image_rect
            .unwrap()
            .3,
        276.0
    );
    let at = |x: usize, y: usize| &pixels.pixels()[(y * 480 + x) * 4..][..3];
    assert_eq!(at(100, 10), [245; 3]);
    assert_eq!(at(200, 150), [0, 0, 255]);
    let mut hidpi = PixelBuffer::new(960, 640, [255; 3]).unwrap();
    s.render_into(&mut hidpi.surface_mut(), 480, 320, 2.0)
        .unwrap();
    assert_eq!(
        s.inner
            .media_view(s.view.unwrap())
            .unwrap()
            .image_rect
            .unwrap()
            .3,
        276.0
    );
}
#[test]
fn touch_double_tap_toggles_focal_zoom_and_fit_in_both_modes() {
    for mode in [ReadingMode::Continuous, ReadingMode::Paginated] {
        let (book, mut s, mut pixels, p) = setup(false, mode);
        open(&book, &mut s, p, &mut pixels);
        let id = s.view.unwrap();
        let point = (200.0, 180.0);
        s.primary_tap_at(point, Duration::from_millis(100));
        assert_eq!(s.inner.media_view(id).unwrap().zoom, 1.0);
        s.primary_tap_at(point, Duration::from_millis(200));
        assert_eq!(s.inner.media_view(id).unwrap().zoom, 2.0);
        s.primary_tap_at(point, Duration::from_millis(300));
        s.primary_tap_at(point, Duration::from_millis(400));
        assert_eq!(s.inner.media_view(id).unwrap().zoom, 1.0);
    }
}
#[test]
fn mouse_click_counts_use_host_timing_without_touch_fallback() {
    let (book, mut s, mut pixels, p) = setup(false, ReadingMode::Continuous);
    open(&book, &mut s, p, &mut pixels);
    let id = s.view.unwrap();
    for (ms, count, expected) in [
        (0, 1, 1.0),
        (300, 1, 1.0),
        (900, 2, 2.0),
        (1000, 3, 2.0),
        (2000, 1, 2.0),
        (2600, 2, 1.0),
    ] {
        let now = Duration::from_millis(ms);
        s.pointer_moved(Some((200.0, 180.0)));
        s.pointer_button(
            PointerButtonInput {
                pressed: true,
                click_count: count,
                extend_selection: false,
            },
            now,
        );
        s.pointer_button(
            PointerButtonInput {
                pressed: false,
                click_count: count,
                extend_selection: false,
            },
            now + Duration::from_millis(20),
        );
        assert_eq!(s.inner.media_view(id).unwrap().zoom, expected);
    }
}
#[test]
fn chrome_focus_is_contained_and_fit_and_close_work() {
    let (book, mut s, mut pixels, p) = setup(false, ReadingMode::Continuous);
    open(&book, &mut s, p, &mut pixels);
    let id = s.view.unwrap();
    let document = s.viewer().revisions();
    s.overlay_key(OverlayKey::Tab { reverse: false });
    assert_eq!(s.focus, 1);
    s.overlay_key(OverlayKey::Activate);
    assert_eq!(s.inner.media_view(id).unwrap().zoom, 1.5);
    s.overlay_key(OverlayKey::Reset);
    assert_eq!(s.inner.media_view(id).unwrap().zoom, 1.0);
    assert_eq!(s.viewer().revisions().position, document.position);
    assert_eq!(s.viewer().revisions().semantics, document.semantics);
    s.overlay_key(OverlayKey::Escape);
    assert!(!s.has_overlay());
    assert!(s.inner.media_view(id).is_none());
}
#[test]
fn image_context_menu_expands_linked_images_and_focus_stays_on_available_actions() {
    for linked in [false, true] {
        let (book, mut s, mut pixels, p) = setup(linked, ReadingMode::Continuous);
        assert!(s.context_menu(Some(p)));
        service(&book, &mut s);
        assert!(s.menu.is_some());
        assert!(s.view.is_none());
        s.overlay_key(OverlayKey::Tab { reverse: false });
        assert_eq!(s.focus, usize::from(linked));
        s.focus = 0;
        s.overlay_key(OverlayKey::Activate);
        assert!(s.view.is_some());
        assert!(s.menu.is_none());
        s.render_into(&mut pixels.surface_mut(), 480, 320, 1.0)
            .unwrap();
    }
}
#[test]
fn drags_and_toolbar_taps_do_not_trigger_double_tap_or_document_input() {
    let (book, mut s, mut pixels, p) = setup(false, ReadingMode::Continuous);
    open(&book, &mut s, p, &mut pixels);
    let id = s.view.unwrap();
    let document = (
        s.viewer().continuous_scroll_metrics(),
        s.viewer().selection(),
    );
    s.primary_tap_at((200.0, 180.0), Duration::ZERO);
    s.pointer_moved(Some((200.0, 180.0)));
    s.pointer_button(
        PointerButtonInput {
            pressed: true,
            click_count: 1,
            extend_selection: false,
        },
        Duration::from_millis(100),
    );
    s.pointer_moved(Some((240.0, 180.0)));
    s.pointer_moved(Some((200.0, 180.0)));
    s.pointer_button(
        PointerButtonInput {
            pressed: false,
            click_count: 2,
            extend_selection: false,
        },
        Duration::from_millis(140),
    );
    assert_eq!(s.inner.media_view(id).unwrap().zoom, 1.0);
    s.primary_tap_at((180.0, 20.0), Duration::from_millis(200));
    s.primary_tap_at((180.0, 20.0), Duration::from_millis(250));
    assert_eq!(s.inner.media_view(id).unwrap().zoom, 2.25);
    assert_eq!(
        (
            s.viewer().continuous_scroll_metrics(),
            s.viewer().selection()
        ),
        document
    );
    s.dismiss_media();
    assert_eq!(
        (
            s.viewer().continuous_scroll_metrics(),
            s.viewer().selection()
        ),
        document
    );
}
#[test]
fn closing_modal_suppresses_trailing_mouse_release() {
    let (book, mut s, mut pixels, p) = setup(false, ReadingMode::Continuous);
    open(&book, &mut s, p, &mut pixels);
    s.pointer_moved(Some((200.0, 180.0)));
    s.pointer_button(
        PointerButtonInput {
            pressed: true,
            click_count: 1,
            extend_selection: false,
        },
        Duration::ZERO,
    );
    s.dismiss_media();
    s.pointer_button(
        PointerButtonInput {
            pressed: false,
            click_count: 1,
            extend_selection: false,
        },
        Duration::from_millis(100),
    );
    assert!(s.view.is_none());
    assert!(
        !s.take_effects()
            .unwrap()
            .iter()
            .any(|e| matches!(e, SessionEffect::ResolveLink { .. }))
    );
}
