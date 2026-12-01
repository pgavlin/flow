//! Chrome-free media and normalized-input regressions.
use super::*;
use crate::pixels::{PaintTarget, PixelBuffer};
fn setup(linked: bool) -> (DocumentViewer, MediaTarget, (f32, f32)) {
    let mut v = DocumentViewer::new("media", Settings::default());
    v.register_font_resource(crate::test_fonts::charter_regular());
    let source = if linked {
        "plain text\n\n[![sample](image.png)](https://example.org/)"
    } else {
        "plain text\n\n![sample](image.png)"
    };
    v.replace_document(Ok(crate::formats::markdown::parse(
        source,
        Default::default(),
    )
    .unwrap()
    .document));
    v.register_image("image.png", None, 100, 80, [255, 0, 0, 255].repeat(8000));
    let mut surface = PixelBuffer::new(480, 320, [255; 3]).unwrap();
    v.render_into(&mut surface.surface_mut(), 480, 320, 1.0)
        .unwrap();
    let (target, point) = (0..320)
        .step_by(2)
        .find_map(|y| {
            (0..480).step_by(2).find_map(|x| {
                v.media_target_at(Some((x as f32, y as f32)))
                    .map(|t| (t, (x as f32, y as f32)))
            })
        })
        .unwrap();
    v.take_effects();
    (v, target, point)
}
fn viewport() -> MediaViewport {
    MediaViewport {
        width: 320.0,
        height: 200.0,
        density: 1.0,
    }
}
fn primary(v: &mut DocumentViewer, p: (f32, f32)) -> InteractionId {
    match v.begin_input(
        v.document_view_id().unwrap(),
        PointerId(1),
        DocumentInputStart::Primary {
            at: p,
            selection: SelectionIntent {
                unit: SelectionUnit::Character,
                extend: false,
            },
        },
    ) {
        InputOutcome::Capture { interaction, .. } => interaction,
        x => panic!("{x:?}"),
    }
}
#[test]
fn media_views_are_independent_and_not_modal() {
    let (mut v, target, _) = setup(false);
    let position = (v.scroll_y, v.current_page, v.selection, v.focused.clone());
    let a = v.open_media_view(target.clone(), viewport()).unwrap();
    let b = v.open_media_view(target, viewport()).unwrap();
    v.prepare_media_view(a).unwrap();
    v.prepare_media_view(b).unwrap();
    v.media_command(
        a,
        MediaCommand::ZoomBy {
            factor: 2.0,
            focal: (160.0, 100.0),
        },
    )
    .unwrap();
    assert_eq!(v.media_view(a).unwrap().zoom, 2.0);
    assert_eq!(v.media_view(b).unwrap().zoom, 1.0);
    assert_eq!(
        (v.scroll_y, v.current_page, v.selection, v.focused.clone()),
        position
    );
    assert!(
        v.document_command(
            v.document_view_id().unwrap(),
            DocumentCommand::FocusNext {
                reverse: false,
                headings_only: false
            }
        ) != InputOutcome::Stale
    );
    v.close_media_view(a).unwrap();
    assert!(v.media_view(b).is_some());
}
#[test]
fn transparent_content_does_not_clear_or_paint_chrome_and_supports_insets() {
    let (mut v, target, _) = setup(false);
    let id = v
        .open_media_view(
            target,
            MediaViewport {
                width: 100.0,
                height: 80.0,
                density: 1.0,
            },
        )
        .unwrap();
    v.prepare_media_view(id).unwrap();
    let mut surface = PixelBuffer::new(150, 120, [0, 255, 0]).unwrap();
    {
        let mut t = surface.surface_mut();
        let state = t.push_viewport((20, 30), 100, 80);
        v.paint_media_content(id, &mut t).unwrap();
        t.pop_viewport(state);
    }
    let at = |x: usize, y: usize| &surface.pixels()[(y * 150 + x) * 4..][..3];
    assert_eq!(at(0, 0), [0, 255, 0]);
    assert_eq!(at(21, 31), [0, 0, 255]);
    assert_eq!(at(140, 110), [0, 255, 0]);
}
#[test]
fn invalid_density_zero_viewport_and_policy_limits_are_explicit() {
    let (mut v, target, _) = setup(false);
    assert_eq!(
        v.open_media_view(
            target.clone(),
            MediaViewport {
                density: 0.0,
                ..viewport()
            }
        ),
        Err(MediaViewError::Invalid)
    );
    v.set_media_view_options(MediaViewOptions {
        max_views: 1,
        max_zoom: 3.0,
        ..Default::default()
    })
    .unwrap();
    let id = v.open_media_view(target.clone(), viewport()).unwrap();
    assert_eq!(
        v.open_media_view(target, viewport()),
        Err(MediaViewError::Limit)
    );
    v.prepare_media_view(id).unwrap();
    v.media_command(
        id,
        MediaCommand::ZoomBy {
            factor: 100.0,
            focal: (160.0, 100.0),
        },
    )
    .unwrap();
    assert_eq!(v.media_view(id).unwrap().zoom, 3.0);
    v.set_media_viewport(
        id,
        MediaViewport {
            width: 0.0,
            ..viewport()
        },
    )
    .unwrap();
    v.take_effects();
    v.prepare_media_view(id).unwrap();
    assert!(v.media_view(id).unwrap().suspended);
    assert!(
        !v.take_effects()
            .iter()
            .any(|e| matches!(e, ViewerEffect::RequestImagePixels(_)))
    );
}
#[test]
fn closed_views_and_previous_document_targets_cannot_be_revived() {
    let (mut v, target, _) = setup(false);
    let old = v.document_view_id().unwrap();
    let id = v.open_media_view(target.clone(), viewport()).unwrap();
    v.prepare_media_view(id).unwrap();
    v.replace_document(Ok(crate::formats::markdown::parse(
        "replacement",
        Default::default(),
    )
    .unwrap()
    .document));
    assert!(v.media_view(id).is_none());
    assert_eq!(
        v.open_media_view(target, viewport()),
        Err(MediaViewError::Stale)
    );
    assert_ne!(v.document_view_id(), Some(old));
    assert_eq!(
        v.media_command(id, MediaCommand::Fit),
        Err(MediaViewError::Stale)
    );
    assert!(
        v.take_effects()
            .iter()
            .any(|e| matches!(e,ViewerEffect::MediaViewClosed{id:x,reason:MediaCloseReason::DocumentChanged} if *x==id))
    );
}
#[test]
fn suspend_does_not_save_media_views() {
    let (mut v, target, _) = setup(false);
    let id = v.open_media_view(target.clone(), viewport()).unwrap();
    let saved = v.suspend_with_document(
        "other",
        crate::formats::markdown::parse("other", Default::default())
            .unwrap()
            .document,
    );
    assert!(v.media_view(id).is_none());
    v.activate_session(saved);
    assert!(v.media_view(id).is_none());
    assert_eq!(
        v.open_media_view(target, viewport()),
        Err(MediaViewError::Stale)
    );
}
#[test]
fn primary_image_activation_emits_intent_without_opening_a_view() {
    let (mut v, _, p) = setup(false);
    let id = primary(&mut v, p);
    assert!(matches!(v.end_input(id, p), InputOutcome::Release { .. }));
    assert!(
        v.take_effects()
            .iter()
            .any(|e| matches!(e, ViewerEffect::InspectMedia { .. }))
    );
    v.set_media_view_options(MediaViewOptions {
        max_views: 0,
        ..Default::default()
    })
    .unwrap();
}
#[test]
fn linked_image_activation_is_distinct_from_context_inspection() {
    let (mut v, _, p) = setup(true);
    let id = primary(&mut v, p);
    v.end_input(id, p);
    let effects = v.take_effects();
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, ViewerEffect::FollowLink(_)))
    );
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, ViewerEffect::InspectMedia { .. }))
    );
    let context = v.context_target(Some(p)).unwrap();
    assert!(context.media.is_some());
    assert!(context.action.is_some());
}
#[test]
fn drag_back_cancellation_and_stale_release_never_activate() {
    let (mut v, _, p) = setup(true);
    let id = primary(&mut v, p);
    v.update_input(id, DocumentInputUpdate::DragStarted((p.0 + 20.0, p.1)));
    v.update_input(id, DocumentInputUpdate::Position(p));
    v.end_input(id, p);
    assert!(
        !v.take_effects()
            .iter()
            .any(|e| matches!(e, ViewerEffect::FollowLink(_)))
    );
    let id = primary(&mut v, p);
    assert!(matches!(
        v.cancel_input(id, CancelReason::FocusLost),
        InputOutcome::Release { .. }
    ));
    assert_eq!(v.end_input(id, p), InputOutcome::Stale);
    let id = primary(&mut v, p);
    v.cancel_inputs(CancelReason::PresentationChanged);
    assert!(
        v.take_effects()
            .iter()
            .any(|e| matches!(e,ViewerEffect::InputReleased{interaction,..} if *interaction==id))
    );
    assert_eq!(v.end_input(id, p), InputOutcome::Stale);
}
#[test]
fn resize_cancels_capture_without_clearing_retained_selection() {
    let (mut v, _, p) = setup(true);
    let id = primary(&mut v, p);
    v.update_input(id, DocumentInputUpdate::DragStarted((p.0 + 20.0, p.1)));
    let selection = v.selection;
    v.resize((400, 300));
    assert_eq!(v.selection, selection);
    assert_eq!(v.end_input(id, p), InputOutcome::Stale);
}
#[test]
fn failed_upgrade_keeps_preview_and_does_not_repeat_requests_at_same_tier() {
    let (mut v, target, _) = setup(false);
    let id = v.open_media_view(target, viewport()).unwrap();
    v.prepare_media_view(id).unwrap();
    let geometry = v.media_view(id).unwrap().image_rect;
    for e in v.take_effects() {
        if let ViewerEffect::RequestImagePixels(r) = e {
            v.fail_image_pixels(&r);
        }
    }
    v.prepare_media_view(id).unwrap();
    assert_eq!(v.media_view(id).unwrap().image_rect, geometry);
    assert!(v.media_view(id).unwrap().raster_size.is_some());
    assert!(
        !v.take_effects()
            .iter()
            .any(|e| matches!(e, ViewerEffect::RequestImagePixels(_)))
    );
}
#[test]
fn trimming_preserves_preview_and_charged_pinned_allocations() {
    let (mut v, target, _) = setup(false);
    let id = v.open_media_view(target, viewport()).unwrap();
    v.prepare_media_view(id).unwrap();
    let before = v.image_resource_stats().live_pixel_bytes;
    v.trim_image_cache();
    assert_eq!(v.media_view(id).unwrap().raster_size, Some((100, 80)));
    assert!(v.image_resource_stats().live_pixel_bytes >= before);
    v.close_media_view(id).unwrap();
    assert_eq!(v.image_resource_stats().live_pixel_bytes, 0);
}
#[test]
fn loading_view_can_open_before_intrinsic_metadata() {
    let mut v = DocumentViewer::new("loading", Settings::default());
    v.register_font_resource(crate::test_fonts::charter_regular());
    v.replace_document(Ok(crate::formats::markdown::parse(
        "![sample](unknown.png)",
        Default::default(),
    )
    .unwrap()
    .document));
    let node = v
        .document
        .as_ref()
        .unwrap()
        .nodes()
        .find(|(_, n)| matches!(n.kind, flow::NodeKind::Image(_)))
        .unwrap()
        .0;
    let target = v.media_target(node).unwrap();
    let id = v.open_media_view(target, viewport()).unwrap();
    v.prepare_media_view(id).unwrap();
    assert_eq!(v.media_view(id).unwrap().intrinsic_size, None);
    assert!(
        v.take_effects()
            .iter()
            .any(|e| matches!(e, ViewerEffect::RequestImageMetadata(_)))
    );
}

#[test]
fn shared_media_load_is_canceled_only_after_its_last_view_closes() {
    let (mut v, target, _) = setup(false);
    let a = v.open_media_view(target.clone(), viewport()).unwrap();
    let b = v.open_media_view(target, viewport()).unwrap();
    v.prepare_media_view(a).unwrap();
    v.prepare_media_view(b).unwrap();
    let requests: Vec<_> = v
        .take_effects()
        .into_iter()
        .filter_map(|e| {
            if let ViewerEffect::RequestImagePixels(r) = e {
                Some(r)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    v.close_media_view(a).unwrap();
    assert!(v.accepts_image_response(request));
    v.close_media_view(b).unwrap();
    assert!(!v.accepts_image_response(request));
    assert!(!v.provide_image_pixels(
        request.clone(),
        ImagePixels::from_rgba(1, 1, vec![255; 4]).unwrap()
    ));
}

#[test]
fn closing_inspection_does_not_cancel_a_document_owned_ticket() {
    let (mut v, target, _) = setup(false);
    let id = v.open_media_view(target, viewport()).unwrap();
    v.prepare_media_view(id).unwrap();
    let request = v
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
    let document_request = v.renderer.issue_image_load(request.clone());
    v.close_media_view(id).unwrap();
    assert!(!v.accepts_image_response(&request));
    assert!(v.accepts_image_response(&document_request));
}

#[test]
fn binding_replacement_and_font_changes_refresh_locally_without_changing_identity() {
    let (mut v, target, _) = setup(false);
    let id = v.open_media_view(target, viewport()).unwrap();
    v.prepare_media_view(id).unwrap();
    let resource = v.media_view(id).unwrap().resource;
    v.register_svg(resource,r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><text y="20">label</text></svg>"#).unwrap();
    v.take_effects();
    v.prepare_media_view(id).unwrap();
    let snapshot = v.media_view(id).unwrap();
    assert_eq!(snapshot.intrinsic_size, Some((200.0, 100.0)));
    assert_eq!(snapshot.state, MediaLoadState::Ready);
    assert_eq!(&*snapshot.description, "sample");
    assert!(!v.take_effects().iter().any(|e| matches!(
        e,
        ViewerEffect::RequestImagePixels(_) | ViewerEffect::RequestImageMetadata(_)
    )));
    v.register_font_resource(crate::test_fonts::charter_bold());
    assert!(v.media_view(id).unwrap().raster_size.is_none());
    v.prepare_media_view(id).unwrap();
    assert_eq!(v.media_view(id).unwrap().image_rect, snapshot.image_rect);
    assert!(!v.take_effects().iter().any(|e| matches!(
        e,
        ViewerEffect::RequestImagePixels(_) | ViewerEffect::RequestImageMetadata(_)
    )));
}

#[test]
fn handled_at_pan_limits_and_stale_foreign_ids_never_authorize_fallback() {
    let (mut a, _, _) = setup(false);
    let (mut b, _, p) = setup(false);
    let foreign = primary(&mut b, p);
    assert_eq!(a.end_input(foreign, p), InputOutcome::Stale);
    let view = a.document_view_id().unwrap();
    let InputOutcome::Capture { interaction, .. } = a.begin_input(
        view,
        PointerId(5),
        DocumentInputStart::Pan {
            at: (200.0, 100.0),
            axis: Axis::Vertical,
        },
    ) else {
        panic!("capture")
    };
    assert_eq!(
        a.update_input(interaction, DocumentInputUpdate::Position((200.0, 200.0))),
        InputOutcome::Handled
    );
    assert_eq!(
        a.update_input(interaction, DocumentInputUpdate::Position((200.0, 10000.0))),
        InputOutcome::Handled
    );
    assert!(matches!(
        a.end_input(interaction, (200.0, 10000.0)),
        InputOutcome::Release { .. }
    ));
    assert_eq!(
        a.begin_input(
            view,
            PointerId(5),
            DocumentInputStart::Pan {
                at: (200.0, 100.0),
                axis: Axis::Horizontal
            }
        ),
        InputOutcome::Unhandled
    );
}

#[test]
fn context_handles_are_scoped_and_input_mutations_publish_revisions() {
    let (mut v, _, p) = setup(true);
    let context = v.context_target(Some(p)).unwrap();
    let action = context.action.unwrap();
    let view = v.document_view_id().unwrap();
    let before = v.revisions();
    let line = &v.layout.blocks[0].lines[0];
    let point = (
        v.layout_x + line.runs[0].x + 2.0,
        v.renderer.settings().theme.page_margin + line.y + line.height / 2.0,
    );
    let InputOutcome::Capture { interaction, .. } = v.begin_input(
        view,
        PointerId(4),
        DocumentInputStart::Primary {
            at: point,
            selection: SelectionIntent {
                unit: SelectionUnit::Word,
                extend: false,
            },
        },
    ) else {
        panic!("capture")
    };
    assert!(v.revisions().semantics > before.semantics);
    v.end_input(interaction, point);
    v.replace_document(Ok(crate::formats::markdown::parse(
        "replacement",
        Default::default(),
    )
    .unwrap()
    .document));
    let current = v.document_view_id().unwrap();
    assert_eq!(
        v.document_command(current, DocumentCommand::ActivateTarget(action)),
        InputOutcome::Stale
    );
}

#[test]
fn viewport_limits_are_configurable_and_unsafe_geometry_is_rejected() {
    let (mut v, target, _) = setup(false);
    let wide = MediaViewport {
        width: 1_500_000.0,
        height: 100.0,
        density: 1.0,
    };
    assert_eq!(
        v.open_media_view(target.clone(), wide),
        Err(MediaViewError::Invalid)
    );
    assert_eq!(
        v.set_media_view_options(MediaViewOptions {
            max_zoom: f32::MAX,
            ..Default::default()
        }),
        Err(MediaViewError::Invalid)
    );
    v.set_media_view_options(MediaViewOptions {
        max_viewport_axis: 2_000_000.0,
        ..Default::default()
    })
    .unwrap();
    let id = v.open_media_view(target, wide).unwrap();
    v.prepare_media_view(id).unwrap();
    let rect = v.media_view(id).unwrap().image_rect.unwrap();
    assert!(rect.0 > 700_000.0);
    assert!(
        [rect.0, rect.1, rect.2, rect.3]
            .iter()
            .all(|n| n.is_finite())
    );
    assert_eq!(
        v.set_media_viewport(
            id,
            MediaViewport {
                density: f32::MAX,
                ..wide
            }
        ),
        Err(MediaViewError::Invalid)
    );
}

#[test]
fn loading_failure_is_observable_without_engine_labels_and_retry_recovers() {
    let mut v = DocumentViewer::new("loading", Settings::default());
    v.replace_document(Ok(crate::formats::markdown::parse(
        "![sample](unknown.png)",
        Default::default(),
    )
    .unwrap()
    .document));
    let node = v
        .document
        .as_ref()
        .unwrap()
        .nodes()
        .find(|(_, n)| matches!(n.kind, flow::NodeKind::Image(_)))
        .unwrap()
        .0;
    let id = v
        .open_media_view(v.media_target(node).unwrap(), viewport())
        .unwrap();
    v.prepare_media_view(id).unwrap();
    let request = v
        .take_effects()
        .into_iter()
        .find_map(|e| {
            if let ViewerEffect::RequestImageMetadata(r) = e {
                Some(r)
            } else {
                None
            }
        })
        .unwrap();
    v.fail_image_metadata(&request);
    v.prepare_media_view(id).unwrap();
    let snapshot = v.media_view(id).unwrap();
    assert_eq!(snapshot.state, MediaLoadState::Failed);
    assert_eq!(
        snapshot.failure,
        Some(MediaFailure::Acquisition { metadata: true })
    );
    let mut pixels = PixelBuffer::new(320, 200, [1, 2, 3]).unwrap();
    let before = pixels.pixels().to_vec();
    v.paint_media_content(id, &mut pixels.surface_mut())
        .unwrap();
    assert_eq!(pixels.pixels(), before);
    v.retry_image(&request);
    v.prepare_media_view(id).unwrap();
    assert_eq!(v.media_view(id).unwrap().state, MediaLoadState::Loading);
    let retry = v
        .take_effects()
        .into_iter()
        .find_map(|e| {
            if let ViewerEffect::RequestImageMetadata(r) = e {
                Some(r)
            } else {
                None
            }
        })
        .unwrap();
    assert!(v.provide_image_intrinsic_metadata(retry, 10.5, 5.25));
    v.prepare_media_view(id).unwrap();
    assert_eq!(v.media_view(id).unwrap().intrinsic_size, Some((10.5, 5.25)));
}

#[test]
fn media_alpha_composites_over_the_host_backdrop() {
    let (mut v, target, _) = setup(false);
    v.register_image("image.png", None, 100, 80, [255, 0, 0, 128].repeat(8000));
    let id = v
        .open_media_view(
            target,
            MediaViewport {
                width: 100.0,
                height: 80.0,
                density: 1.0,
            },
        )
        .unwrap();
    v.prepare_media_view(id).unwrap();
    let mut pixels = PixelBuffer::new(100, 80, [0, 0, 255]).unwrap();
    v.paint_media_content(id, &mut pixels.surface_mut())
        .unwrap();
    assert_eq!(&pixels.pixels()[..4], &[127, 0, 128, 255]);
}

#[test]
fn nonmodal_media_creation_does_not_steal_document_capture() {
    let (mut v, target, p) = setup(true);
    let capture = primary(&mut v, p);
    let id = v.open_media_view(target, viewport()).unwrap();
    assert!(matches!(
        v.end_input(capture, p),
        InputOutcome::Release { .. }
    ));
    assert!(v.media_view(id).is_some());
    assert!(
        v.take_effects()
            .iter()
            .any(|e| matches!(e, ViewerEffect::FollowLink(_)))
    );
}
