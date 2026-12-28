use blitz_traits::node_id::NodeId;
use std::collections::VecDeque;
use std::time::Duration;
use stylo_taffy::CopyStyleGetters;

use blitz_traits::{
    events::{
        BlitzInputEvent, BlitzPointerEvent, DomEventData, MouseEventButton, MouseEventButtons,
        PointerKind,
    },
    navigation::{NavigationOptions, NavigationTarget},
    time::Timestamp,
};
use markup5ever::local_name;
use style::values::computed::{Overflow, TouchAction, UserSelect};
use style_dom::ElementState;
use taffy::AbsoluteAxis;

use crate::{
    BaseDocument,
    node::{ScrollbarRef, SpecialElementData},
    scrolling::{FlingState, ScrollAnimationState},
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PanState {
    pub(crate) target: NodeId,
    pub(crate) last_x: f32,
    pub(crate) last_y: f32,
    /// Whether horizontal panning is permitted by the `touch-action` property.
    pub(crate) allow_x: bool,
    /// Whether vertical panning is permitted by the `touch-action` property.
    pub(crate) allow_y: bool,
    pub(crate) samples: VecDeque<PanSample>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PanSample {
    pub(crate) time: Timestamp,
    pub(crate) dx: f32,
    pub(crate) dy: f32,
}

/// Only pointer movement within this long before a touch is released contributes to the
/// velocity of the resulting fling.
const FLING_SAMPLE_WINDOW: Duration = Duration::from_millis(100);

/// Two clicks within this long of each other (and close enough together) count as a
/// double click.
const MULTI_CLICK_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ScrollbarDragState {
    /// The thumb being dragged
    pub(crate) scrollbar: ScrollbarRef,
    /// Last pointer position along the drag axis, in page coordinates
    pub(crate) last_pos: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DragMode {
    /// We are not currently dragging
    None,
    /// Waiting for selectstart's default action.
    PendingSelection { x: f32, y: f32 },
    /// We are currently dragging a selection (probably mouse)
    Selecting,
    /// Selectstart was canceled; this drag cannot select until release.
    SelectionCancelled,
    /// We are currently panning the document with a drag (probably touch)
    Panning(PanState),
    /// We are currently dragging a scrollbar thumb
    ScrollbarDrag(ScrollbarDragState),
}

impl DragMode {
    pub(crate) fn take(&mut self) -> DragMode {
        std::mem::replace(self, DragMode::None)
    }
}

impl PanState {
    fn update(&mut self, time: Timestamp, screen_x: f32, screen_y: f32) -> (f64, f64) {
        // Constrain panning to the axes permitted by the `touch-action` property. Positions are
        // still tracked on both axes so that deltas remain correct after a disallowed movement.
        let dx = if self.allow_x {
            (screen_x - self.last_x) as f64
        } else {
            0.0
        };
        let dy = if self.allow_y {
            (screen_y - self.last_y) as f64
        } else {
            0.0
        };
        self.last_x = screen_x;
        self.last_y = screen_y;

        self.samples.push_back(PanSample {
            time,
            // TODO: account for scroll delta not applied due to clamping
            dx: dx as f32,
            dy: dy as f32,
        });

        // Remove samples older than the fling window
        let is_stale = |sample: &PanSample| (time - sample.time) > FLING_SAMPLE_WINDOW;
        if self.samples.len() > 50 && is_stale(self.samples.front().unwrap()) {
            let idx = self.samples.partition_point(is_stale);
            // FIXME: use truncate_front once stable
            for _ in 0..idx {
                self.samples.pop_front();
            }
        }

        (dx, dy)
    }

    fn generate_fling(&self, time: Timestamp) -> Option<FlingState> {
        // Generate "fling"
        if let Some(last_sample) = self.samples.back()
            && time >= last_sample.time
            && (time - last_sample.time) < FLING_SAMPLE_WINDOW
        {
            let idx = self
                .samples
                .partition_point(|sample| (time - sample.time) > FLING_SAMPLE_WINDOW);

            // Compute pan_time (in ms). Will always be <= the fling window as we ignore
            // samples older than that.
            let pan_start_time = self.samples[idx].time;
            let pan_time = (time - pan_start_time).as_secs_f64() * 1000.0;

            // Avoid division by 0
            if pan_time > 0.0 {
                let (pan_x, pan_y) = self
                    .samples
                    .iter()
                    .skip(idx)
                    .fold((0.0, 0.0), |(dx, dy), sample| {
                        (dx + sample.dx as f64, dy + sample.dy as f64)
                    });

                let x_velocity = if pan_x.abs() > pan_y.abs() {
                    pan_x / pan_time
                } else {
                    0.0
                };

                let y_velocity = if pan_y.abs() > pan_x.abs() {
                    pan_y / pan_time
                } else {
                    0.0
                };

                return Some(FlingState {
                    target: self.target,
                    last_seen_time: time,
                    x_velocity: x_velocity * 2.0,
                    y_velocity: y_velocity * 2.0,
                });
            }
        }

        None
    }
}

/// Compute which axes a touch pan gesture starting on `node_id` is allowed to scroll, according to
/// the `touch-action` property.
///
/// Per the Pointer Events spec the effective behaviour is the intersection of the `touch-action`
/// values of the target and its ancestors up to and including the nearest ancestor that implements
/// the pan (the nearest scroll container which can actually scroll on that axis), so the walk stops
/// per-axis at that scroller: `touch-action` values on elements *above* it do not restrict pans it
/// handles. `touch-action: none` blocks panning entirely, `pan-x`/`pan-y` restrict it to a single
/// axis, and `auto` / `manipulation` permit both.
fn touch_action_pan_axes(doc: &BaseDocument, node_id: NodeId) -> (bool, bool) {
    let pan_x_flags = TouchAction::AUTO | TouchAction::MANIPULATION | TouchAction::PAN_X;
    let pan_y_flags = TouchAction::AUTO | TouchAction::MANIPULATION | TouchAction::PAN_Y;

    let mut allow_x = true;
    let mut allow_y = true;
    // Whether the nearest scroller for the axis has been reached (its own `touch-action` counts,
    // but its ancestors' do not).
    let mut done_x = false;
    let mut done_y = false;
    let mut current = Some(node_id);
    while let Some(id) = current {
        let node = &doc.nodes[id];
        if let Some(style) = node.primary_styles() {
            let touch_action = style.clone_touch_action();
            if !done_x {
                allow_x &= touch_action.intersects(pan_x_flags);
            }
            if !done_y {
                allow_y &= touch_action.intersects(pan_y_flags);
            }

            let scrolls_x = matches!(style.clone_overflow_x(), Overflow::Scroll | Overflow::Auto)
                && node.scroll_width() > node.client_width();
            let scrolls_y = matches!(style.clone_overflow_y(), Overflow::Scroll | Overflow::Auto)
                && node.scroll_height() > node.client_height();
            done_x |= scrolls_x;
            done_y |= scrolls_y;

            if (done_x || !allow_x) && (done_y || !allow_y) {
                break;
            }
        }
        current = node.parent;
    }

    (allow_x, allow_y)
}

pub(crate) fn handle_pointermove(
    doc: &mut BaseDocument,
    target: NodeId,
    event: &BlitzPointerEvent,
    timestamp: Timestamp,
) -> bool {
    let (x, y) = (event.client_x(), event.client_y());
    let buttons = event.buttons;

    let mut changed = doc.set_pointer_hover_to(event.id, x, y);

    // Check if we've moved enough to be considered a selection drag (2px threshold).
    // A captured pointer is being dragged by the application, so it doesn't select text.
    if buttons != MouseEventButtons::None
        && doc.drag_mode == DragMode::None
        && doc.pointer_capture_target(event.id).is_none()
    {
        let dx = event.page_x() - doc.mousedown_position.x;
        let dy = event.page_y() - doc.mousedown_position.y;
        if dx.abs() > 2.0 || dy.abs() > 2.0 {
            match event.id.kind() {
                PointerKind::Mouse | PointerKind::Pen => {
                    let selection_target = doc.mousedown_node_id.filter(|&id| {
                        let node = &doc.nodes[id];
                        !node.element_data().is_some_and(|el| {
                            matches!(el.special_data, SpecialElementData::TextInput(_))
                        }) && node
                            .primary_styles()
                            .is_some_and(|style| style.clone_user_select() == UserSelect::Auto)
                            && node.parent.is_some_and(|parent| {
                                doc.nodes[parent].primary_styles().is_some_and(|style| {
                                    style.clone_user_select() != UserSelect::None
                                })
                            })
                    });
                    if let Some(target) = selection_target {
                        doc.drag_mode = DragMode::PendingSelection { x, y };
                        doc.queue_ua_event_front(target, DomEventData::SelectStart, timestamp);
                    }
                }
                PointerKind::Finger => {
                    let (allow_x, allow_y) = touch_action_pan_axes(doc, target);
                    // If `touch-action` forbids panning on both axes (e.g. `touch-action: none`)
                    // there is nothing to scroll, so don't enter the panning drag mode.
                    if allow_x || allow_y {
                        doc.drag_mode = DragMode::Panning(PanState {
                            target,
                            last_x: event.screen_x(),
                            last_y: event.screen_y(),
                            allow_x,
                            allow_y,
                            samples: VecDeque::with_capacity(200),
                        });
                    }
                }
            }
        }
    }

    if let DragMode::Panning(state) = &mut doc.drag_mode {
        let target = state.target;
        let (dx, dy) = state.update(timestamp, event.screen_x(), event.screen_y());

        let has_changed = doc.scroll_chain_by(Some(target), dx, dy, timestamp);
        return has_changed;
    }

    if let DragMode::ScrollbarDrag(state) = &mut doc.drag_mode {
        let ScrollbarRef { node_id, axis } = state.scrollbar;
        let pos = match axis {
            AbsoluteAxis::Horizontal => event.page_x(),
            AbsoluteAxis::Vertical => event.page_y(),
        };
        let delta_px = (pos - state.last_pos) as f64;
        state.last_pos = pos;

        // Thumb px -> content px. scroll_by uses wheel-delta semantics
        // (positive delta decreases the offset), so negate.
        let ratio = doc.nodes[node_id].scrollbar_drag_ratio(axis);
        let (dx, dy) = match axis {
            AbsoluteAxis::Horizontal => (-delta_px * ratio, 0.0),
            AbsoluteAxis::Vertical => (0.0, -delta_px * ratio),
        };
        let has_changed = doc.scroll_chain_by(Some(node_id), dx, dy, timestamp);
        return has_changed;
    }

    let Some(hit) = doc.hit(x, y) else {
        return changed;
    };

    if changed {
        doc.queue_ua_event(
            hit.node_id,
            DomEventData::MouseEnter(event.clone()),
            timestamp,
        );
    }

    // `target` is the event's canonicalized target (never a layout-generated
    // node), while the hit may be an anonymous block (e.g. bare text wrapped
    // in an anonymous box). Compare against the hit's canonical DOM ancestor
    // so selection drags keep working over anonymous blocks.
    if doc.nearest_non_anonymous_ancestor(hit.node_id) != Some(target) {
        return changed;
    }

    let node = &mut doc.nodes[target];
    let Some(el) = node.data.downcast_element_mut() else {
        // Handle text selection extension for non-element nodes
        if buttons != MouseEventButtons::None
            && doc.drag_mode == DragMode::Selecting
            && doc.extend_text_selection_to_point(x, y)
        {
            changed = true;
        }
        return changed;
    };

    let disabled = el.attr(local_name!("disabled")).is_some();
    if disabled {
        return changed;
    }

    let final_layout = el.layout_data().final_layout;
    if let SpecialElementData::TextInput(ref mut text_input_data) = el.special_data {
        if buttons == MouseEventButtons::None {
            return changed;
        }

        let content_box_offset = taffy::Point {
            x: final_layout.padding.left + final_layout.border.left,
            y: final_layout.padding.top
                + final_layout.border.top
                + text_input_data.vertical_centering_offset(final_layout.content_box_height()),
        };

        let scroll_offset = text_input_data.scroll_offset;
        let (scroll_x, scroll_y) = if text_input_data.is_multiline {
            (0.0, scroll_offset)
        } else {
            (scroll_offset, 0.0)
        };

        let previous_selection = text_input_data.selection_endpoints();
        text_input_data.extend_selection_to_point(
            &mut doc.font_ctx.lock().unwrap(),
            &mut doc.layout_ctx,
            taffy::Point {
                x: hit.x - content_box_offset.x + scroll_x,
                y: hit.y - content_box_offset.y + scroll_y,
            },
        );
        let (selection_changed, selection) =
            text_input_data.selection_change_events(previous_selection, true);
        if let Some(selection) = selection {
            doc.queue_ua_event(target, DomEventData::Select(selection), timestamp);
        }
        if selection_changed {
            doc.queue_selectionchange(target, timestamp);
        }

        changed = true;
    } else if (event.is_mouse() || event.is_pen())
        && buttons != MouseEventButtons::None
        && doc.drag_mode == DragMode::Selecting
        && doc.extend_text_selection_to_point(x, y)
    {
        changed = true;
    }

    changed
}

/// Record that the pointer has pressed, for counting clicks and detecting drags, and stop
/// a scroll that is under way. Runs for every `pointerdown`, including one whose default
/// action was prevented.
pub(crate) fn record_pointerdown(
    doc: &mut BaseDocument,
    event: &BlitzPointerEvent,
    timestamp: Timestamp,
) {
    let (x, y) = (event.page_x(), event.page_y());
    // Compute click count using the previous mousedown position (before updating)
    // This handles both double-click detection and text input word/line selection
    // TODO: For text inputs, only increment click count if click maps to the same/similar caret position
    doc.click_count = if doc
        .last_mousedown_time
        .is_some_and(|last| timestamp >= last && (timestamp - last) < MULTI_CLICK_INTERVAL)
        && (doc.mousedown_position.x - x).abs() <= 2.0
        && (doc.mousedown_position.y - y).abs() <= 2.0
    {
        doc.click_count + 1
    } else {
        1
    };

    // Update mousedown tracking for next click and selection drag detection
    doc.last_mousedown_time = Some(timestamp);
    doc.mousedown_position = taffy::Point { x, y };
    doc.drag_mode = DragMode::None;
    doc.scroll_animation = ScrollAnimationState::None;
}

/// The default action of a `pointerdown`, which [`record_pointerdown`] has recorded.
pub(crate) fn handle_pointerdown(
    doc: &mut BaseDocument,
    target: NodeId,
    event: &BlitzPointerEvent,
    timestamp: Timestamp,
) {
    let (x, y) = (event.client_x(), event.client_y());
    let (button, mods) = (event.button, event.mods);

    // A finger only moves focus once it is lifted without panning (see `handle_pointerup`)
    let moves_focus = button == MouseEventButton::Main && !event.is_finger();

    let Some(hit) = doc.hit(x, y) else {
        // Clear text selection when clicking outside any element
        doc.clear_text_selection();
        if moves_focus {
            doc.clear_focus_at(timestamp);
        }
        return;
    };

    // Scrollbar thumb drags take precedence over content interactions and
    // are not dispatched to the page (matching native scrollbars). A
    // faded-out thumb doesn't capture: the click goes to the content.
    if button == MouseEventButton::Main {
        if let (_, Some(scrollbar)) = doc.hit_with_scrollbar(x, y)
            && doc.scrollbar_opacity(scrollbar.node_id) > 0.0
        {
            doc.drag_mode = DragMode::ScrollbarDrag(ScrollbarDragState {
                scrollbar,
                last_pos: match scrollbar.axis {
                    AbsoluteAxis::Horizontal => event.page_x(),
                    AbsoluteAxis::Vertical => event.page_y(),
                },
            });
            doc.shell_provider.request_redraw();
            return;
        }
    }

    // Use hit.node_id for determining the actual clicked element.
    // This may differ from `target` for anonymous blocks (which are layout children
    // but not DOM children), so we use the hit result for text selection.
    let actual_target = hit.node_id;

    // Check what kind of element we're dealing with and extract needed info
    enum ClickTarget {
        TextInput {
            content_box_offset: taffy::Point<f32>,
            /// Scroll offset of the input along each axis, in CSS pixels.
            scroll: taffy::Point<f32>,
        },
        Disabled,
        SelectableText,
    }

    let click_target = {
        let node = &doc.nodes[actual_target];
        match node.data.downcast_element() {
            Some(el) if el.has_attr(local_name!("disabled")) => ClickTarget::Disabled,
            Some(el) => {
                if let SpecialElementData::TextInput(ref text_input_data) = el.special_data {
                    let content_box_offset = taffy::Point {
                        x: node.final_layout().padding.left + node.final_layout().border.left,
                        y: node.final_layout().padding.top
                            + node.final_layout().border.top
                            + node.text_input_v_centering_offset() as f32,
                    };
                    let scroll_offset = text_input_data.scroll_offset;
                    let scroll = if text_input_data.is_multiline {
                        taffy::Point {
                            x: 0.0,
                            y: scroll_offset,
                        }
                    } else {
                        taffy::Point {
                            x: scroll_offset,
                            y: 0.0,
                        }
                    };
                    ClickTarget::TextInput {
                        content_box_offset,
                        scroll,
                    }
                } else {
                    ClickTarget::SelectableText
                }
            }
            None => ClickTarget::SelectableText,
        }
    };

    match click_target {
        ClickTarget::Disabled => (),
        ClickTarget::SelectableText => {
            // Handle text selection for non-input elements
            if let Some((inline_root_id, byte_offset)) = doc.find_text_position(x, y) {
                doc.set_text_selection(inline_root_id, byte_offset, inline_root_id, byte_offset);
                doc.shell_provider.request_redraw();
            } else {
                doc.clear_text_selection();
            }

            if moves_focus {
                doc.focus_nearest_focussable_ancestor_at(target, timestamp);
            }
        }
        ClickTarget::TextInput {
            content_box_offset,
            scroll,
        } => {
            // Clear general text selection when focusing a text input
            doc.clear_text_selection();

            let point = taffy::Point {
                x: hit.x - content_box_offset.x + scroll.x,
                y: hit.y - content_box_offset.y + scroll.y,
            };

            // Now get mutable access to the text input
            let click_count = doc.click_count;
            let node = &mut doc.nodes[actual_target];
            let el = node.data.downcast_element_mut().unwrap();
            let (selection_changed, selection) =
                if let SpecialElementData::TextInput(ref mut text_input_data) = el.special_data {
                    let previous_selection = text_input_data.selection_endpoints();
                    text_input_data.click_at_point(
                        &mut doc.font_ctx.lock().unwrap(),
                        &mut doc.layout_ctx,
                        point,
                        click_count,
                        mods.shift(),
                    );
                    text_input_data.selection_change_events(previous_selection, true)
                } else {
                    (false, None)
                };

            doc.set_focus_to_at(hit.node_id, timestamp);
            if let Some(selection) = selection {
                doc.queue_ua_event(actual_target, DomEventData::Select(selection), timestamp);
            }
            if selection_changed {
                doc.queue_selectionchange(actual_target, timestamp);
            }
        }
    }
}

/// Runs for every `pointerup`, including one whose default action was prevented: the drag
/// under way still ends and the click is still dispatched, as neither is `pointerup`'s
/// default action.
pub(crate) fn handle_pointerup(
    doc: &mut BaseDocument,
    target: NodeId,
    event: &BlitzPointerEvent,
    default_prevented: bool,
    timestamp: Timestamp,
) {
    if doc.devtools().highlight_hover {
        let mut node = doc.get_node(target).unwrap();
        if event.button == MouseEventButton::Secondary {
            if let Some(parent_id) = node.layout_parent.get() {
                node = doc.get_node(parent_id).unwrap();
            }
        }
        doc.debug_log_node(node.id);
        doc.devtools_mut().highlight_hover = false;
        return;
    }

    // Reset Document's drag state to DragMode::None, storing the state
    // locally for use within this function
    let drag_mode = doc.drag_mode.take();

    // Don't dispatch click if we were doing a text selection drag or panning
    // the document with a touch. Nor for a prevented touch or pen: that may be a
    // prevented `touchend`, which does suppress the click.
    let do_click = drag_mode == DragMode::None && (!default_prevented || event.is_mouse());

    // Repaint so a dragged scrollbar thumb drops its active styling, and
    // restart its fade-out delay now that the drag no longer holds it shown
    if let DragMode::ScrollbarDrag(state) = &drag_mode {
        doc.show_scrollbars(state.scrollbar.node_id);
        doc.shell_provider.request_redraw();
    }

    if let DragMode::Panning(state) = &drag_mode
        && !default_prevented
        && let Some(fling) = state.generate_fling(timestamp)
    {
        doc.scroll_animation = ScrollAnimationState::Fling(fling);
        doc.shell_provider.request_redraw();
    }

    if do_click {
        match event.button {
            MouseEventButton::Main => {
                if event.is_finger() {
                    doc.focus_nearest_focussable_ancestor_at(target, timestamp);
                }
                doc.queue_ua_event(target, DomEventData::Click(event.clone()), timestamp);
            }
            MouseEventButton::Secondary => {
                doc.queue_ua_event(target, DomEventData::AuxClick(event.clone()), timestamp);
                doc.queue_ua_event(target, DomEventData::ContextMenu(event.clone()), timestamp);
            }
            MouseEventButton::Auxiliary | MouseEventButton::Fourth | MouseEventButton::Fifth => {
                doc.queue_ua_event(target, DomEventData::AuxClick(event.clone()), timestamp);
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ClickOptions {
    /// Whether the click comes from the user, and not from script
    pub is_trusted: bool,
    /// Whether an ancestor of the target can be what the click activates
    pub bubbles: bool,
}

/// A checkbox or radio button that a click has toggled, see [`BaseDocument::toggle_for_click`]
pub struct ToggledControl {
    node_id: NodeId,
    is_radio: bool,
    was_checked: bool,
    /// The checkedness before, of the control and of the checked radio buttons in its group
    previous: Vec<(NodeId, bool)>,
}

impl BaseDocument {
    /// Toggle the checkbox or radio button that is the target of a click. Browsers do this
    /// before the listeners of the event run, so that these see the new state. Once they ran,
    /// pass the result to [`finish_toggle`](Self::finish_toggle).
    ///
    /// Returns `None` for other targets.
    pub fn toggle_for_click(&mut self, node_id: NodeId) -> Option<ToggledControl> {
        let element = self.get_node_mut(node_id)?.element_data_mut()?;
        if element.name.local != local_name!("input") || element.has_attr(local_name!("disabled")) {
            return None;
        }
        let is_radio = match element.attr(local_name!("type")) {
            Some("checkbox") => false,
            Some("radio") => true,
            _ => return None,
        };
        // A control that was never in the document has no state yet
        if let SpecialElementData::None = element.special_data {
            let checked = element.has_attr(local_name!("checked"));
            element.special_data = SpecialElementData::CheckboxInput(checked);
        }
        let was_checked = element.checkbox_input_checked()?;
        let group = element
            .attr(local_name!("name"))
            .filter(|_| is_radio)
            .map(str::to_string);

        let mut previous = vec![(node_id, was_checked)];
        if let Some(name) = group {
            previous.extend(self.nodes.iter().filter_map(|(id, node)| {
                let element = node.element_data()?;
                (id != node_id
                    && element.attr(local_name!("name")) == Some(&name)
                    && element.checkbox_input_checked() == Some(true))
                .then_some((id, true))
            }));
            self.toggle_radio(name, node_id);
        } else {
            self.set_checkedness(node_id, is_radio || !was_checked);
        }
        Some(ToggledControl {
            node_id,
            is_radio,
            was_checked,
            previous,
        })
    }

    /// Undo the toggle if a listener prevented the default action of the click. Otherwise
    /// queue the `input` and `change` events, and move the focus if the click is by the user.
    pub fn finish_toggle(
        &mut self,
        toggled: ToggledControl,
        default_prevented: bool,
        is_trusted: bool,
        timestamp: Timestamp,
    ) {
        let ToggledControl {
            node_id,
            is_radio,
            was_checked,
            previous,
        } = toggled;
        if default_prevented {
            for (node_id, was_checked) in previous {
                self.set_checkedness(node_id, was_checked);
            }
            return;
        }

        // A listener may have removed the control
        let Some(node) = self
            .get_node(node_id)
            .filter(|node| node.flags.is_in_document())
        else {
            return;
        };
        let checked = node
            .element_data()
            .and_then(|element| element.checkbox_input_checked())
            .unwrap_or(false);
        // A radio button changes only by being checked, and a listener may have checked
        // another one of its group
        if !is_radio || (checked && !was_checked) {
            let value = checked.to_string();
            let input = DomEventData::Input(BlitzInputEvent {
                value: value.clone(),
            });
            self.queue_ua_event(node_id, input, timestamp);
            let change = DomEventData::Change(BlitzInputEvent { value });
            self.queue_ua_event(node_id, change, timestamp);
        }
        if is_trusted {
            self.set_focus_to_at(node_id, timestamp);
        }
    }

    fn set_checkedness(&mut self, node_id: NodeId, checked: bool) {
        if self.get_node(node_id).is_none() {
            return;
        }
        self.snapshot_node_and(node_id, ElementState::CHECKED, |node| {
            if let Some(element) = node.element_data_mut() {
                element.set_checkbox_input_checked(checked);
            }
            node.mark_ancestors_dirty();
        });
    }
}

pub(crate) fn handle_click(
    doc: &mut BaseDocument,
    target: NodeId,
    event: &BlitzPointerEvent,
    options: ClickOptions,
    timestamp: Timestamp,
) {
    let mut maybe_node_id = Some(target);
    'matched: {
        while let Some(node_id) = maybe_node_id {
            let maybe_element = {
                let node = &mut doc.nodes[node_id];
                node.data.downcast_element_mut()
            };

            let Some(el) = maybe_element else {
                maybe_node_id = doc.nodes[node_id].parent;
                continue;
            };

            let disabled = el.attr(local_name!("disabled")).is_some();
            if disabled {
                break 'matched;
            }

            if el.is_reset_button() {
                if let Some(form_owner) = doc.controls_to_form.get(&node_id).copied() {
                    doc.queue_reset_form(form_owner, timestamp);
                }
                break 'matched;
            }

            if let SpecialElementData::TextInput(_) = el.special_data {
                break 'matched;
            }

            match el.name.local {
                // Clicked through their label. A click on the control itself is toggled by the
                // caller, before the listeners of the event run.
                local_name!("input")
                    if matches!(el.attr(local_name!("type")), Some("checkbox" | "radio")) =>
                {
                    if let Some(toggled) = doc.toggle_for_click(node_id) {
                        doc.finish_toggle(toggled, false, options.is_trusted, timestamp);
                    }
                    break 'matched;
                }
                // Activating the first <summary> of a <details> element toggles
                // the details' `open` attribute (expand/collapse).
                local_name!("summary") => {
                    if let Some(parent_id) = doc.nodes[node_id].parent {
                        let parent = &doc.nodes[parent_id];
                        let is_first_summary = parent
                            .data
                            .is_element_with_tag_name(&local_name!("details"))
                            && parent.children.iter().copied().find(|&child_id| {
                                doc.nodes[child_id]
                                    .data
                                    .is_element_with_tag_name(&local_name!("summary"))
                            }) == Some(node_id);

                        if is_first_summary {
                            doc.toggle_details_open(parent_id);
                            if options.is_trusted {
                                doc.set_focus_to_at(node_id, timestamp);
                            }
                            break 'matched;
                        }
                    }
                }
                // Clicking labels triggers click, and possibly input event, of associated input
                local_name!("label") => {
                    if let Some(target_node_id) =
                        doc.label_bound_input_element(node_id).map(|n| n.id)
                    {
                        // Apply default click event action for target node
                        let target_node = doc.get_node_mut(target_node_id).unwrap();
                        let disabled = target_node
                            .element_data()
                            .is_some_and(|el| el.has_attr(local_name!("disabled")));
                        let syn_event = target_node.synthetic_click_event_data(event.mods);
                        // Not back up to this label
                        let options = ClickOptions {
                            bubbles: false,
                            ..options
                        };
                        handle_click(doc, target_node_id, &syn_event, options, timestamp);
                        if !disabled && options.is_trusted {
                            doc.set_focus_to_at(target_node_id, timestamp);
                        }
                        break 'matched;
                    }
                }
                local_name!("a") => {
                    if let Some(href) = el.attr(local_name!("href")).map(str::to_string) {
                        let target = el
                            .attr(local_name!("target"))
                            .map(NavigationTarget::from_attr)
                            .unwrap_or_default();
                        // Script may only open a window while it handles input by the user
                        if target == NavigationTarget::Blank && !doc.take_user_activation(options) {
                            break 'matched;
                        }
                        if let Some(url) = doc.url.resolve_relative(&href) {
                            // If the link only differs from the current document URL by its
                            // fragment (this includes links whose href is just `#fragment`),
                            // perform in-page fragment navigation (scrolling) instead of a
                            // full navigation.
                            if target == NavigationTarget::Self_
                                && url.fragment().is_some()
                                && doc.url.is_same_document(&url)
                            {
                                doc.scroll_to_fragment(url.fragment().unwrap_or_default());
                            } else {
                                doc.navigation_provider.navigate_to(
                                    NavigationOptions::new(url, None, doc.id()).with_target(target),
                                );
                            }
                        } else {
                            #[cfg(feature = "tracing")]
                            tracing::warn!("{href} is not parseable as a url. : {:?}", *doc.url);
                        }
                        break 'matched;
                    } else {
                        #[cfg(feature = "tracing")]
                        tracing::info!("Clicked link without href: {:?}", el.attrs());
                    }
                }
                local_name!("input") | local_name!("button") if el.is_submit_button() => {
                    if let Some(form_owner) = doc.controls_to_form.get(&node_id).copied() {
                        doc.queue_submit_form(form_owner, Some(node_id), timestamp);
                        break 'matched;
                    }
                }
                #[cfg(feature = "file-input")]
                local_name!("input") if el.attr(local_name!("type")) == Some("file") => {
                    use crate::qual_name;
                    // Script may only open a dialog while it handles input by the user
                    if !doc.take_user_activation(options) {
                        break 'matched;
                    }
                    let el = doc.nodes[node_id].element_data_mut().unwrap();
                    //TODO: Handle accept attribute https://developer.mozilla.org/en-US/docs/Web/HTML/Reference/Attributes/accept by passing an appropriate filter
                    let multiple = el.attr(local_name!("multiple")).is_some();
                    let files = doc.shell_provider.open_file_dialog(multiple, None);

                    if let Some(file) = files.first() {
                        el.attrs
                            .set(qual_name!("value", html), &file.to_string_lossy());
                    }
                    let text_content = match files.len() {
                        0 => crate::form::EMPTY_FILE_INPUT_LABEL.to_string(),
                        1 => files
                            .first()
                            .unwrap()
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string(),
                        x => format!("{x} Files Selected"),
                    };

                    if files.is_empty() {
                        el.special_data = SpecialElementData::None;
                    } else {
                        el.special_data = SpecialElementData::FileInput(files.into())
                    }
                    // An input that was never in the document has no label yet
                    let child_text_id = doc.nodes[node_id]
                        .children
                        .get(1)
                        .and_then(|&label_id| doc.nodes[label_id].children.first().copied());
                    if let Some(text_data) =
                        child_text_id.and_then(|id| doc.nodes[id].text_data_mut())
                    {
                        text_data.content = text_content;
                    }
                    break 'matched;
                }
                _ => {}
            }

            if !options.bubbles {
                break 'matched;
            }

            // No match. Recurse up to parent.
            maybe_node_id = doc.nodes[node_id].parent;
        }
    }
}
