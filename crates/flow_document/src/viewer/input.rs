//! Scoped document interactions and semantic commands.
//!
//! Hosts normalize device coordinates to logical document-viewport coordinates,
//! recognize clicks/drags/gestures, and bind keys. The engine owns hit-testing,
//! selection geometry, activation, and overflow ownership. A confirmed tap uses
//! [`DocumentCommand::Activate`]; do not also replay a handled mouse sequence.
//!
//! Start with [`DocumentViewer::begin_input`], retain the returned interaction ID,
//! then route updates and end/cancel by that ID, including outside the hit region.
//! Only [`InputOutcome::Unhandled`] permits fallback. A clamp remains handled;
//! stale input must never be retried against the replacement document.
//!
//! Hosts classify drag slop before sending [`DocumentInputUpdate::DragStarted`].
//! That transition permanently suppresses activation, even after dragging back.
//! Word/block selection starts immediately; links use character selection and
//! activate immediately on a valid non-drag release, without a click timer.
//!
//! A horizontal pan inside overflow belongs to that content. Otherwise supported
//! continuous-document scrolling owns the pan. Paginated page swipes and wheel
//! thresholds belong to hosts, not to clamped overflow. One document interaction
//! can be active at a time; competing starts do not steal capture.
//!
//! Focus/capture loss and presentation changes require cancellation. Document
//! replacement, suspension, and incompatible geometry publication cancel captures
//! automatically and emit [`ViewerEffect::InputReleased`]. Retained selection and
//! reading state are not cleared. Resolve input against prepared/presented geometry,
//! not an implicit reflow. [`DocumentViewer::advance_input`] supplies time only for
//! selection-edge navigation, not gesture recognition.
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Host-assigned contact identity; not a platform pointer object.
pub struct PointerId(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Opaque owner/document/sequence identity, invalid after release or cancellation.
pub struct InteractionId {
    document: DocumentViewId,
    sequence: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Host-recognized axis, fixed for the lifetime of a pan.
pub enum Axis {
    Horizontal,
    Vertical,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Semantic selection granularity, normally bound to platform click counts.
pub enum SelectionUnit {
    Character,
    Word,
    Block,
}
#[derive(Clone, Copy, Debug)]
/// Selection requested at primary down; extension retains the existing anchor.
pub struct SelectionIntent {
    pub unit: SelectionUnit,
    pub extend: bool,
}
#[derive(Clone, Copy, Debug)]
/// A primary press or already-recognized pan, in logical viewport coordinates.
pub enum DocumentInputStart {
    /// Resolve the original candidate/anchor. Word/block selection starts immediately;
    /// links use character selection and activate on a matching non-drag release.
    Primary {
        at: (f32, f32),
        selection: SelectionIntent,
    },
    /// Begin after host drag recognition. Horizontal overflow owns horizontal pans;
    /// otherwise supported continuous scrolling owns them. Ownership persists at limits.
    Pan { at: (f32, f32), axis: Axis },
}
#[derive(Clone, Copy, Debug)]
/// Position updates do not recognize a drag; hosts must send `DragStarted`.
pub enum DocumentInputUpdate {
    Position((f32, f32)),
    DragStarted((f32, f32)),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Why an interaction ended without activation.
pub enum CancelReason {
    FocusLost,
    CaptureLost,
    DocumentChanged,
    GeometryChanged,
    PresentationChanged,
    Canceled,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Input routing result. Only `Unhandled` authorizes another recipient/fallback.
///
/// Accepted begins acquire logical capture (and platform capture if necessary).
/// End/cancel releases it once. Late/wrong-owner IDs are `Stale`, not new input;
/// `Unavailable` means usable prepared geometry is not yet available.
pub enum InputOutcome {
    Unhandled,
    Handled,
    Capture {
        pointer: PointerId,
        interaction: InteractionId,
    },
    Release {
        pointer: PointerId,
        interaction: InteractionId,
    },
    Stale,
    Unavailable,
}
#[derive(Clone, Debug, PartialEq)]
/// Engine-issued scoped navigation action, including generated actions.
/// Execute through `ActivateTarget`, not by extracting a URL.
pub struct ActionTarget {
    document: DocumentViewId,
    identity: Arc<NavigationIdentity>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
/// Document and pointer location of an intent; `None` denotes focused activation.
pub struct InteractionOrigin {
    pub document: DocumentViewId,
    pub point: Option<(f32, f32)>,
}
#[derive(Clone, Debug, PartialEq)]
/// Read-only context description for host-owned menus; does not open engine UI.
/// Nested action/media handles validate their document generation on execution.
pub struct ContextTarget {
    pub description: Arc<str>,
    pub media: Option<MediaTarget>,
    pub action: Option<ActionTarget>,
    pub origin: InteractionOrigin,
}
#[derive(Clone, Debug)]
/// One-shot semantic operations, independent of platform keys and widgets.
/// Image activation emits `InspectMedia`; context description emits
/// `ContextAvailable`. Neither installs an engine-owned modal presentation.
pub enum DocumentCommand {
    /// Confirmed tap at a logical point, or keyboard focus for `None`. Do not also
    /// replay primary press/release after this command is handled.
    Activate(Option<(f32, f32)>),
    DescribeContext(Option<(f32, f32)>),
    ActivateTarget(ActionTarget),
    ScrollAt {
        at: (f32, f32),
        axis: Axis,
        delta: (f32, f32),
    },
    FocusNext {
        reverse: bool,
        headings_only: bool,
    },
    ClearSelection,
    CopySelection,
}
struct Active {
    id: InteractionId,
    pointer: PointerId,
    kind: Kind,
    last: (f32, f32),
    dragged: bool,
}
enum Kind {
    Primary {
        media: Option<MediaTarget>,
        target: Option<Arc<NavigationIdentity>>,
    },
    Pan {
        owner: Option<OverflowOwner>,
        axis: Axis,
    },
}
#[derive(Default)]
pub(super) struct InputState {
    active: Option<Active>,
}
fn finite(p: (f32, f32)) -> bool {
    p.0.is_finite() && p.1.is_finite()
}
impl DocumentViewer {
    pub(super) fn track_input_change<R>(&mut self, change: impl FnOnce(&mut Self) -> R) -> R {
        let semantic = (
            self.focused.clone(),
            self.selection,
            self.visual_selection,
            self.active_match,
        );
        let position = (
            self.reading_mode,
            self.scroll_y.to_bits(),
            self.current_page,
            self.page_anchor,
        );
        let revision = self.revisions;
        let result = change(self);
        if semantic
            != (
                self.focused.clone(),
                self.selection,
                self.visual_selection,
                self.active_match,
            )
        {
            if self.revisions.semantics == revision.semantics {
                self.revisions.semantics = self.revisions.semantics.wrapping_add(1);
            }
            self.request_redraw();
        }
        if position
            != (
                self.reading_mode,
                self.scroll_y.to_bits(),
                self.current_page,
                self.page_anchor,
            )
        {
            if self.revisions.position == revision.position {
                self.revisions.position = self.revisions.position.wrapping_add(1);
            }
            self.request_redraw();
        }
        result
    }
    pub(super) fn input_is_active(&self, id: InteractionId) -> bool {
        self.input_state.active.as_ref().is_some_and(|a| a.id == id)
    }
    /// Update hover without starting an interaction. `None` clears hover.
    pub fn hover_at(&mut self, view: DocumentViewId, point: Option<(f32, f32)>) -> InputOutcome {
        if self.document_view_id() != Some(view) {
            return InputOutcome::Stale;
        }
        let old = self.hovered_link.clone();
        self.pointer_position = point.filter(|p| finite(*p));
        self.refresh_hover();
        if old != self.hovered_link {
            self.request_redraw();
        }
        InputOutcome::Handled
    }
    /// Resolve a normalized start against current prepared geometry and capture it.
    /// A competing begin is handled without replacing the active interaction.
    pub fn begin_input(
        &mut self,
        view: DocumentViewId,
        pointer: PointerId,
        start: DocumentInputStart,
    ) -> InputOutcome {
        self.track_input_change(|v| v.reduce_begin_input(view, pointer, start))
    }
    fn reduce_begin_input(
        &mut self,
        view: DocumentViewId,
        pointer: PointerId,
        start: DocumentInputStart,
    ) -> InputOutcome {
        if self.document_view_id() != Some(view) {
            return InputOutcome::Stale;
        }
        if self.input_state.active.is_some() {
            return InputOutcome::Handled;
        }
        let at = match start {
            DocumentInputStart::Primary { at, .. } | DocumentInputStart::Pan { at, .. } => at,
        };
        if !finite(at) {
            return InputOutcome::Handled;
        }
        if self.composed.blocks.is_empty() {
            return InputOutcome::Unavailable;
        }
        let kind = match start {
            DocumentInputStart::Primary { selection, .. } => {
                self.pointer_position = Some(at);
                let target = self
                    .navigation_target_at_pointer(at.0, at.1)
                    .map(|t| Arc::new(t.identity()));
                let media = if target
                    .as_ref()
                    .and_then(|id| self.navigation.target(id))
                    .is_some_and(|t| {
                        t.flow_destination().is_some() || t.generated_action().is_some()
                    }) {
                    None
                } else {
                    self.media_target_at(Some(at))
                };
                if media.is_none() {
                    let previous = self.selection;
                    self.begin_pointer_selection(match selection.unit {
                        SelectionUnit::Character => 1,
                        SelectionUnit::Word => 2,
                        SelectionUnit::Block => 3,
                    });
                    if selection.extend
                        && let (Some(old), Some(drag)) = (previous, &mut self.selection_drag)
                    {
                        drag.base.anchor = old.anchor;
                        self.selection = Some(drag.base);
                    }
                }
                Kind::Primary { media, target }
            }
            DocumentInputStart::Pan { axis, .. } => {
                let owner = if axis == Axis::Horizontal {
                    self.overflow_at(at.0, at.1).map(|p| p.owner)
                } else {
                    None
                };
                if owner.is_none()
                    && !(axis == Axis::Vertical && self.reading_mode == ReadingMode::Continuous)
                {
                    return InputOutcome::Unhandled;
                }
                Kind::Pan { owner, axis }
            }
        };
        let id = InteractionId {
            document: view,
            sequence: media_views::identity(),
        };
        self.input_state.active = Some(Active {
            id,
            pointer,
            kind,
            last: at,
            dragged: false,
        });
        InputOutcome::Capture {
            pointer,
            interaction: id,
        }
    }
    /// Update the captured sequence. Limits/no-ops remain handled; IDs never retarget.
    pub fn update_input(&mut self, id: InteractionId, update: DocumentInputUpdate) -> InputOutcome {
        self.track_input_change(|v| v.reduce_update_input(id, update))
    }
    fn reduce_update_input(
        &mut self,
        id: InteractionId,
        update: DocumentInputUpdate,
    ) -> InputOutcome {
        let Some(mut active) = self.input_state.active.take() else {
            return InputOutcome::Stale;
        };
        if active.id != id {
            self.input_state.active = Some(active);
            return InputOutcome::Stale;
        }
        let p = match update {
            DocumentInputUpdate::Position(p) | DocumentInputUpdate::DragStarted(p) => p,
        };
        if !finite(p) {
            self.input_state.active = Some(active);
            return InputOutcome::Handled;
        }
        if matches!(update, DocumentInputUpdate::DragStarted(_)) {
            active.dragged = true;
            if let Some(d) = &mut self.selection_drag {
                d.moved = true;
            }
        }
        match &active.kind {
            Kind::Primary { .. } => {
                self.hover_at(id.document, Some(p));
                if active.dragged
                    && let Some(position) = self.text_position_at_pointer(p.0, p.1)
                {
                    self.extend_pointer_selection(position);
                }
            }
            Kind::Pan { owner, axis } => {
                let delta = (p.0 - active.last.0, p.1 - active.last.1);
                if let Some(owner) = owner {
                    self.scroll_horizontal(*owner, -delta.0);
                } else if *axis == Axis::Vertical {
                    self.scroll_by(-delta.1);
                }
            }
        }
        active.last = p;
        self.input_state.active = Some(active);
        InputOutcome::Handled
    }
    /// Commit and release. A non-drag primary release must match its original target.
    pub fn end_input(&mut self, id: InteractionId, at: (f32, f32)) -> InputOutcome {
        self.track_input_change(|v| v.reduce_end_input(id, at))
    }
    fn reduce_end_input(&mut self, id: InteractionId, at: (f32, f32)) -> InputOutcome {
        if !finite(at) {
            return self.cancel_input(id, CancelReason::Canceled);
        }
        let result = self.update_input(id, DocumentInputUpdate::Position(at));
        if result == InputOutcome::Stale {
            return result;
        }
        let active = self.input_state.active.take().unwrap();
        if let Kind::Primary { media, target } = active.kind {
            if let Some(media) = media {
                if !active.dragged && self.media_target_at(Some(at)).as_ref() == Some(&media) {
                    self.effects.push(ViewerEffect::InspectMedia {
                        target: media,
                        origin: InteractionOrigin {
                            document: id.document,
                            point: Some(at),
                        },
                    });
                }
            } else {
                if !active.dragged
                    && self
                        .navigation_target_at_pointer(at.0, at.1)
                        .map(|t| t.identity())
                        .as_ref()
                        != target.as_deref()
                    && let Some(d) = &mut self.selection_drag
                {
                    d.activation = None;
                }
                self.finish_pointer_selection();
            }
        }
        InputOutcome::Release {
            pointer: active.pointer,
            interaction: id,
        }
    }
    /// Release without activation, preserving retained selection and reading state.
    pub fn cancel_input(&mut self, id: InteractionId, _reason: CancelReason) -> InputOutcome {
        if self.input_state.active.as_ref().is_none_or(|a| a.id != id) {
            return InputOutcome::Stale;
        }
        let a = self.input_state.active.take().unwrap();
        self.selection_drag = None;
        self.last_selection_page_turn = None;
        InputOutcome::Release {
            pointer: a.pointer,
            interaction: id,
        }
    }
    /// Cancel capture after host focus/capture loss or a presentation transition.
    /// Emits `InputReleased` so the host can release corresponding platform capture.
    pub fn cancel_inputs(&mut self, reason: CancelReason) {
        if let Some(a) = self.input_state.active.take() {
            self.selection_drag = None;
            self.last_selection_page_turn = None;
            self.effects.push(ViewerEffect::InputReleased {
                pointer: a.pointer,
                interaction: a.id,
                reason,
            });
        }
    }
    /// Execute one scoped semantic command. Never replay a handled command as input.
    pub fn document_command(
        &mut self,
        view: DocumentViewId,
        command: DocumentCommand,
    ) -> InputOutcome {
        self.track_input_change(|v| v.reduce_document_command(view, command))
    }
    fn reduce_document_command(
        &mut self,
        view: DocumentViewId,
        command: DocumentCommand,
    ) -> InputOutcome {
        if self.document_view_id() != Some(view) {
            return InputOutcome::Stale;
        }
        if self.composed.blocks.is_empty()
            && matches!(
                command,
                DocumentCommand::Activate(Some(_))
                    | DocumentCommand::DescribeContext(Some(_))
                    | DocumentCommand::ScrollAt { .. }
            )
        {
            return InputOutcome::Unavailable;
        }
        match command {
            DocumentCommand::Activate(at) => {
                let context = self.context_target(at);
                if let Some(ContextTarget {
                    action: Some(action),
                    ..
                }) = context
                {
                    self.focused = Some((*action.identity).clone());
                    self.activate_focused();
                } else if let Some(ContextTarget {
                    media: Some(media), ..
                }) = context
                {
                    self.effects.push(ViewerEffect::InspectMedia {
                        target: media,
                        origin: InteractionOrigin {
                            document: view,
                            point: at,
                        },
                    });
                } else {
                    return InputOutcome::Unhandled;
                }
            }
            DocumentCommand::DescribeContext(at) => {
                self.cancel_inputs(CancelReason::PresentationChanged);
                let Some(target) = self.context_target(at) else {
                    return InputOutcome::Unhandled;
                };
                self.effects.push(ViewerEffect::ContextAvailable(target));
            }
            DocumentCommand::ActivateTarget(target) => {
                if target.document != view || self.navigation.target(&target.identity).is_none() {
                    return InputOutcome::Stale;
                }
                self.focused = Some((*target.identity).clone());
                self.activate_focused();
            }
            DocumentCommand::ScrollAt { at, axis, delta } => {
                if !finite(at) || !finite(delta) {
                    return InputOutcome::Handled;
                }
                if axis == Axis::Horizontal {
                    if let Some(p) = self.overflow_at(at.0, at.1) {
                        self.scroll_horizontal(p.owner, delta.0);
                    } else {
                        return InputOutcome::Unhandled;
                    }
                } else if self.reading_mode == ReadingMode::Continuous {
                    self.scroll_by(delta.1);
                } else {
                    return InputOutcome::Unhandled;
                }
            }
            DocumentCommand::FocusNext {
                reverse,
                headings_only,
            } => {
                self.focus_adjacent(if reverse { -1 } else { 1 }, headings_only);
            }
            DocumentCommand::ClearSelection => {
                self.clear_selection();
            }
            DocumentCommand::CopySelection => {
                self.copy_selection();
            }
        }
        InputOutcome::Handled
    }
    /// Describe a pointer target, or logical focus for `None`, without opening UI.
    pub fn context_target(&self, point: Option<(f32, f32)>) -> Option<ContextTarget> {
        let view = self.document_view_id()?;
        let target = if let Some((x, y)) = point {
            self.navigation_target_at_pointer(x, y)
        } else {
            self.focused
                .as_ref()
                .and_then(|id| self.navigation.target(id))
        };
        let action = target
            .filter(|t| t.flow_destination().is_some() || t.generated_action().is_some())
            .map(|t| ActionTarget {
                document: view,
                identity: Arc::new(t.identity()),
            });
        let media = self.media_target_at(point);
        let description = media
            .as_ref()
            .map(|m| self.media_description(m.node))
            .unwrap_or_else(|| target.map_or("Content", |t| t.label.as_str()).into());
        (action.is_some() || media.is_some()).then_some(ContextTarget {
            description,
            media,
            action,
            origin: InteractionOrigin {
                document: view,
                point,
            },
        })
    }
}
