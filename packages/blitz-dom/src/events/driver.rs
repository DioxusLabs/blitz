use crate::Document;
use blitz_traits::events::{
    BlitzClipboardEvent, BlitzDragDataStoreMode, BlitzDragEvent, BlitzDragOperation,
    BlitzPointerEvent, DomEvent, DomEventData, EventDispatchSource, EventState, Point,
    PointerCoords, UiEvent, UiEventData,
};
use blitz_traits::node_id::NodeId;
use blitz_traits::time::Timestamp;

pub trait EventHandler {
    fn handle_event(
        &mut self,
        chain: &[NodeId],
        event: &mut DomEvent,
        doc: &mut dyn Document,
        event_state: &mut EventState,
    );
}

pub struct NoopEventHandler;
impl EventHandler for NoopEventHandler {
    fn handle_event(
        &mut self,
        _chain: &[NodeId],
        _event: &mut DomEvent,
        _doc: &mut dyn Document,
        _event_state: &mut EventState,
    ) {
        // Do nothing
    }
}

pub struct EventDriver<'doc, Handler: EventHandler> {
    doc: &'doc mut dyn Document,
    handler: Handler,
}

impl<'doc, Handler: EventHandler> EventDriver<'doc, Handler> {
    pub fn new(doc: &'doc mut dyn Document, handler: Handler) -> Self {
        EventDriver { doc, handler }
    }

    pub fn handle_pointer_move(
        &mut self,
        event: &BlitzPointerEvent,
        timestamp: Timestamp,
    ) -> Option<NodeId> {
        let mut doc = self.doc.inner_mut();

        let prev_hover_node_id = doc.hover_node_id;
        let changed = doc.set_pointer_hover_to(event.id, event.client_x(), event.client_y());
        let hover_node_id = doc.hover_node_id;

        drop(doc);

        if !changed {
            return prev_hover_node_id;
        }

        self.dispatch_hover_change(prev_hover_node_id, hover_node_id, event, timestamp);

        hover_node_id
    }

    /// End hover when the pointer leaves the document, dispatching out/leave
    /// events to the previously hovered chain
    pub fn handle_pointer_leave(&mut self, event: &BlitzPointerEvent, timestamp: Timestamp) {
        let mut doc = self.doc.inner_mut();
        let prev_hover_node_id = doc.hover_node_id;
        doc.clear_hover();
        drop(doc);

        self.dispatch_hover_change(prev_hover_node_id, None, event, timestamp);
    }

    fn dispatch_hover_change(
        &mut self,
        prev_hover_node_id: Option<NodeId>,
        hover_node_id: Option<NodeId>,
        event: &BlitzPointerEvent,
        timestamp: Timestamp,
    ) {
        let doc = self.doc.inner();
        let mut old_chain = prev_hover_node_id
            .map(|id| doc.node_chain(id))
            .unwrap_or_default();
        let mut new_chain = hover_node_id
            .map(|id| doc.node_chain(id))
            .unwrap_or_default();
        old_chain.reverse();
        new_chain.reverse();

        // Find the difference in the node chain of the last hovered objected and the newest
        let old_len = old_chain.len();
        let new_len = new_chain.len();

        let first_difference_index = old_chain
            .iter()
            .zip(&new_chain)
            .position(|(old, new)| old != new)
            .unwrap_or_else(|| old_len.min(new_len));

        drop(doc);

        let is_mouse = event.is_mouse();

        if let Some(target) = prev_hover_node_id {
            self.dispatch_input_event(target, DomEventData::PointerOut(event.clone()), timestamp);
            if is_mouse {
                self.dispatch_input_event(target, DomEventData::MouseOut(event.clone()), timestamp);
            }

            // Send an mouseleave event to all old elements on the chain
            for node_id in old_chain
                .get(first_difference_index..)
                .unwrap_or(&[])
                .iter()
            {
                self.dispatch_input_event(
                    *node_id,
                    DomEventData::PointerLeave(event.clone()),
                    timestamp,
                );
                if is_mouse {
                    self.dispatch_input_event(
                        *node_id,
                        DomEventData::MouseLeave(event.clone()),
                        timestamp,
                    );
                }
            }
        }

        if let Some(target) = hover_node_id {
            self.dispatch_input_event(target, DomEventData::PointerOver(event.clone()), timestamp);

            if is_mouse {
                self.dispatch_input_event(
                    target,
                    DomEventData::MouseOver(event.clone()),
                    timestamp,
                );
            }

            // Send an mouseenter event to all new elements on the chain
            for node_id in new_chain
                .get(first_difference_index..)
                .unwrap_or(&[])
                .iter()
            {
                self.dispatch_input_event(
                    *node_id,
                    DomEventData::PointerEnter(event.clone()),
                    timestamp,
                );

                if is_mouse {
                    self.dispatch_input_event(
                        *node_id,
                        DomEventData::MouseEnter(event.clone()),
                        timestamp,
                    );
                }
            }
        }
    }

    /// Move the drag target to the node under a drag, dispatching `dragenter` to the new
    /// target and then `dragleave` to the old one
    fn handle_drag_move(&mut self, event: &BlitzDragEvent, timestamp: Timestamp) -> Option<NodeId> {
        let mut doc = self.doc.inner_mut();
        let prev_target = doc
            .drag_target_node_id
            .filter(|id| doc.get_node(*id).is_some());
        let target = doc
            .hit(event.client_x(), event.client_y())
            .and_then(|hit| doc.nearest_non_anonymous_ancestor(hit.node_id))
            .or_else(|| doc.try_root_element().map(|el| el.id));
        doc.drag_target_node_id = target;
        drop(doc);

        if target != prev_target {
            if let Some(target) = target {
                self.dispatch_input_event(
                    target,
                    DomEventData::DragEnter(event.clone()),
                    timestamp,
                );
            }
            if let Some(prev_target) = prev_target {
                self.dispatch_input_event(
                    prev_target,
                    DomEventData::DragLeave(event.clone()),
                    timestamp,
                );
            }
        }

        target
    }

    /// End a drag over the document without a drop, dispatching `dragleave` to the
    /// drag target
    fn handle_drag_leave(&mut self, event: &BlitzDragEvent, timestamp: Timestamp) {
        let mut doc = self.doc.inner_mut();
        let target = doc
            .drag_target_node_id
            .take()
            .filter(|id| doc.get_node(*id).is_some());
        drop(doc);

        if let Some(target) = target {
            self.dispatch_input_event(target, DomEventData::DragLeave(event.clone()), timestamp);
        }
    }

    pub fn handle_ui_event(&mut self, event: UiEvent) {
        // Events queued on the document since a driver last ran come before the new event
        self.flush_pending_events();

        let UiEvent { timestamp, data } = event;
        self.dispatch_ui_event(data, timestamp);
    }

    fn dispatch_ui_event(&mut self, event: UiEventData, timestamp: Timestamp) {
        if matches!(event, UiEventData::WindowFocus | UiEventData::WindowBlur) {
            self.doc
                .inner_mut()
                .set_window_focused(matches!(event, UiEventData::WindowFocus), timestamp);
            self.flush_pending_events();
            return;
        }

        let doc = self.doc.inner();

        // A non-hovering pointer (finger) ends hover once it is lifted or cancelled
        let mut hover_end_event = None;
        // Lifting or cancelling a pointer ends its capture
        let mut capture_end_event = None;
        let mut hover_node_id = doc.hover_node_id;
        let focussed_node_id = doc.focus_node_id;
        let mut drag_target = None;
        let prev_hover = doc.hover_state();
        drop(doc);

        // A document the pointer has left has no say over the cursor
        let is_leave = matches!(event, UiEventData::PointerLeave(_));

        // Update document input state (hover, focus, active, etc)
        match &event {
            UiEventData::PointerMove(event) => {
                hover_node_id = self.handle_pointer_move(event, timestamp);
            }
            UiEventData::PointerDown(event) => {
                hover_node_id = self.handle_pointer_move(event, timestamp);
                let mut doc = self.doc.inner_mut();
                doc.active_node();
                doc.set_mousedown_node_id(hover_node_id);
                if let Some(target) = hover_node_id
                    && doc.focus_node_id == Some(target)
                {
                    doc.finish_pending_composition(target, timestamp);
                }
            }
            UiEventData::PointerUp(event) => {
                hover_node_id = self.handle_pointer_move(event, timestamp);
                let mut doc = self.doc.inner_mut();
                doc.unactive_node();
                capture_end_event = Some(event.clone());

                if event.is_primary && event.is_finger() {
                    hover_end_event = Some(event.clone());
                }
            }
            UiEventData::PointerCancel(event) => {
                hover_node_id = self.handle_pointer_move(event, timestamp);
                let mut doc = self.doc.inner_mut();
                doc.unactive_node();
                capture_end_event = Some(event.clone());

                if event.is_primary && event.is_finger() {
                    hover_end_event = Some(event.clone());
                }
            }
            // A captured pointer keeps hovering its capture target outside the document
            UiEventData::PointerLeave(event)
                if self.doc.inner().pointer_capture_target(event.id).is_some() =>
            {
                return;
            }
            UiEventData::PointerLeave(event) => {
                self.handle_pointer_leave(event, timestamp);
                hover_node_id = None;
            }
            UiEventData::DragOver(event) => {
                // `dragenter` and `dragover` start out proposing the operation the
                // source prefers. The data itself can't be read until the drop.
                let mut data_transfer = event.data_transfer_mut();
                data_transfer.set_mode(BlitzDragDataStoreMode::Protected);
                let drop_effect = data_transfer.default_drop_effect(data_transfer.drop_effect());
                data_transfer.set_drop_effect(drop_effect);
                drop(data_transfer);

                drag_target = self.handle_drag_move(event, timestamp);

                // Nothing to drop on rejects the drop. Otherwise `dragover` starts from
                // the same `dropEffect` that `dragenter` did.
                let drop_effect = match drag_target {
                    Some(_) => drop_effect,
                    None => BlitzDragOperation::None,
                };
                event.data_transfer_mut().set_drop_effect(drop_effect);
            }
            // A drop goes to the node that the last `DragOver` accepted it for, not to
            // whatever is under the pointer now
            UiEventData::Drop(event) => {
                let mut doc = self.doc.inner_mut();
                drag_target = doc
                    .drag_target_node_id
                    .take()
                    .filter(|id| doc.get_node(*id).is_some());
                drop(doc);

                if drag_target.is_none() {
                    event
                        .data_transfer_mut()
                        .set_drop_effect(BlitzDragOperation::None);
                    return;
                }
            }
            UiEventData::DragLeave(event) => {
                self.handle_drag_leave(event, timestamp);
                return;
            }
            _ => {}
        };

        let target = match event {
            UiEventData::PointerMove(_) => hover_node_id,
            UiEventData::PointerUp(_) => hover_node_id,
            UiEventData::PointerDown(_) => hover_node_id,
            UiEventData::PointerCancel(_) => hover_node_id,
            UiEventData::PointerLeave(_) => hover_node_id,
            UiEventData::Wheel(_) => hover_node_id,
            UiEventData::KeyUp(_) => focussed_node_id,
            UiEventData::KeyDown(_) => focussed_node_id,
            UiEventData::Ime(_) => focussed_node_id,
            UiEventData::Paste(_) => focussed_node_id,
            UiEventData::AppleStandardKeybinding(_) => focussed_node_id,
            UiEventData::DragOver(_) => drag_target,
            UiEventData::DragLeave(_) => drag_target,
            UiEventData::Drop(_) => drag_target,
            UiEventData::WindowFocus | UiEventData::WindowBlur => unreachable!(),
        };
        // Fall back to the root element. A document without a root element (e.g. an
        // empty iframe sub-document) has no event target, so there is nothing to do.
        let Some(target) = target.or_else(|| self.doc.inner().try_root_element().map(|el| el.id))
        else {
            return;
        };

        match event {
            UiEventData::PointerMove(data) => {
                self.handle_input_pointer_event(target, DomEventData::PointerMove(data), timestamp)
            }
            UiEventData::PointerUp(data) => {
                self.handle_input_pointer_event(target, DomEventData::PointerUp(data), timestamp)
            }
            UiEventData::PointerDown(data) => {
                self.handle_input_pointer_event(target, DomEventData::PointerDown(data), timestamp)
            }
            UiEventData::PointerCancel(data) => self.handle_input_pointer_event(
                target,
                DomEventData::PointerCancel(data),
                timestamp,
            ),
            // Out/leave events were dispatched by `handle_pointer_leave`
            UiEventData::PointerLeave(_) => {}
            UiEventData::WindowFocus | UiEventData::WindowBlur => unreachable!(),
            UiEventData::Wheel(data) => {
                self.dispatch_input_event(target, DomEventData::Wheel(data), timestamp)
            }
            UiEventData::KeyUp(mut data) => {
                data.is_composing |= self.doc.inner().is_composing_node(target);
                self.dispatch_input_event(target, DomEventData::KeyUp(data), timestamp)
            }
            UiEventData::KeyDown(mut data) => {
                let mut doc = self.doc.inner_mut();
                doc.finish_pending_composition(target, timestamp);
                data.is_composing |= doc.is_composing_node(target);
                drop(doc);
                self.dispatch_input_event(target, DomEventData::KeyDown(data), timestamp)
            }
            UiEventData::Ime(data) => {
                self.dispatch_input_event(target, DomEventData::Ime(data), timestamp)
            }
            UiEventData::Paste(text) => {
                let mut doc = self.doc.inner_mut();
                // The text input being pasted into may be focused in a focused sub-document
                if let Some(sub_doc) = doc.subdoc_mut(target) {
                    sub_doc.handle_ui_event(UiEvent::new(UiEventData::Paste(text), timestamp));
                } else {
                    let target = focussed_node_id
                        .or_else(|| doc.find_body_node().map(|body| body.id))
                        .unwrap_or(target);
                    drop(doc);
                    self.dispatch_input_event(
                        target,
                        DomEventData::Paste(BlitzClipboardEvent::for_paste(text)),
                        timestamp,
                    );
                }
            }
            UiEventData::AppleStandardKeybinding(data) => {
                let mut dom_event = DomEvent::new(
                    target,
                    DomEventData::AppleStandardKeybinding(data),
                    EventDispatchSource::Input,
                    timestamp,
                );
                self.run_default_action(&mut dom_event, false);
                self.flush_pending_events();
            }
            UiEventData::DragOver(data) => {
                self.dispatch_input_event(target, DomEventData::DragOver(data), timestamp)
            }
            // `dragleave` was dispatched by `handle_drag_leave`
            UiEventData::DragLeave(_) => {}
            UiEventData::Drop(data) => {
                // The last `dragover` left the operation a drop would perform in
                // `dropEffect`. A drop that nothing accepted is a drag that left.
                let accepted = data.data_transfer().drop_effect() != BlitzDragOperation::None;
                let data = if accepted {
                    data.data_transfer_mut()
                        .set_mode(BlitzDragDataStoreMode::ReadOnly);
                    DomEventData::Drop(data)
                } else {
                    DomEventData::DragLeave(data)
                };
                self.dispatch_input_event(target, data, timestamp);
            }
        };

        // The pointer goes back to hovering whatever is under it
        if let Some(event) = capture_end_event
            && self
                .doc
                .inner_mut()
                .release_pointer_capture_at(event.id, None, timestamp)
        {
            self.handle_pointer_move(&event, timestamp);
            self.flush_pending_events();
        }

        // Update document input state (hover, focus, active, etc)
        if let Some(event) = hover_end_event {
            self.handle_pointer_leave(&event, timestamp);
        }

        // Update the cursor once the event (including any forwarding to a
        // sub-document) has been fully handled
        let doc = self.doc.inner();
        if !is_leave && doc.hover_state() != prev_hover {
            doc.update_cursor();
        }
    }

    pub fn handle_dom_event(&mut self, event: DomEvent) {
        self.doc.inner_mut().queue_event(event);
        self.flush_pending_events();
    }

    fn handle_input_pointer_event(
        &mut self,
        target: NodeId,
        data: DomEventData,
        timestamp: Timestamp,
    ) {
        let event = DomEvent::new(target, data, EventDispatchSource::Input, timestamp);
        self.doc.inner_mut().queue_event(event);
        self.flush_pending_events();
    }

    /// Dispatch a pointer event that comes from user input, along with its compatibility
    /// event, and then run its default action.
    fn dispatch_input_pointer_event(&mut self, mut ptr_event: DomEvent) {
        type MakeData = fn(BlitzPointerEvent) -> DomEventData;
        let (data, make_mouse_data, make_touch_data): (_, Option<MakeData>, MakeData) =
            match &ptr_event.data {
                DomEventData::PointerMove(data) => (
                    data.clone(),
                    Some(DomEventData::MouseMove),
                    DomEventData::TouchMove,
                ),
                DomEventData::PointerDown(data) => (
                    data.clone(),
                    Some(DomEventData::MouseDown),
                    DomEventData::TouchStart,
                ),
                DomEventData::PointerUp(data) => (
                    data.clone(),
                    Some(DomEventData::MouseUp),
                    DomEventData::TouchEnd,
                ),
                // `pointercancel` has no mouse-compatibility event, but does generate a
                // `touchcancel` for touch-like inputs.
                DomEventData::PointerCancel(data) => {
                    (data.clone(), None, DomEventData::TouchCancel)
                }
                _ => return self.dispatch_event(ptr_event),
            };
        let target = ptr_event.target;

        let mut event_state = EventState::default();
        event_state = self.run_handler_event(&mut ptr_event, event_state);
        let mut default_prevented = is_default_prevented(&ptr_event, &event_state);

        // Generate the corresponding compatibility event (mouse events for the
        // mouse, touch events for fingers and pen/stylus input) and expose it to
        // script. The default action is always run on the pointer event, after the
        // compatibility event's handlers (which can also prevent it), so that the
        // shell layer and default actions remain pointer-based.
        if !default_prevented {
            if data.is_mouse() {
                if let Some(make_mouse_data) = make_mouse_data {
                    let mut mouse_event = DomEvent::new(
                        target,
                        make_mouse_data(data),
                        EventDispatchSource::Input,
                        ptr_event.timestamp,
                    );
                    event_state = self.run_handler_event(&mut mouse_event, event_state);
                    default_prevented = is_default_prevented(&mouse_event, &event_state);
                }
            } else if data.is_finger() || data.is_pen() {
                let mut touch_event = DomEvent::new(
                    target,
                    make_touch_data(data),
                    EventDispatchSource::Input,
                    ptr_event.timestamp,
                );
                event_state = self.run_handler_event(&mut touch_event, event_state);
                default_prevented = is_default_prevented(&touch_event, &event_state);
            }
        }

        self.run_default_action(&mut ptr_event, default_prevented);
    }

    fn dispatch_event(&mut self, mut event: DomEvent) {
        let toggled = match event.data {
            DomEventData::Click(_) => self.doc.inner_mut().toggle_for_click(event.target),
            _ => None,
        };
        let event_state = self.run_handler_event(&mut event, EventState::default());
        let default_prevented = is_default_prevented(&event, &event_state);
        match toggled {
            Some(toggled) => {
                let mut doc = self.doc.inner_mut();
                let is_trusted = event.is_trusted();
                doc.finish_toggle(toggled, default_prevented, is_trusted, event.timestamp);
                if !default_prevented {
                    super::queue_double_click(&mut doc, &event);
                }
            }
            None => self.run_default_action(&mut event, default_prevented),
        }
    }

    /// Dispatch the events queued on the document (see [`BaseDocument::queue_event`]) until
    /// none are left. Each event is handed to its handlers and then to the document, either
    /// of which may queue further events.
    ///
    /// Handlers that keep queueing events (e.g. two focus handlers which each focus the
    /// other's node) would otherwise never let this return, so it stops after
    /// `MAX_EVENTS_PER_FLUSH` events and leaves the rest queued for the next flush.
    ///
    /// [`BaseDocument::queue_event`]: crate::BaseDocument::queue_event
    pub fn flush_pending_events(&mut self) {
        const MAX_EVENTS_PER_FLUSH: usize = 1024;

        // Scrollers which settled since they last moved (e.g. after an instant
        // programmatic scroll) fire scrollend after their final scroll event
        self.doc.inner_mut().queue_scrollend_events();

        // Observe an empty queue even when the last event used the entire budget.
        for dispatched in 0..=MAX_EVENTS_PER_FLUSH {
            if dispatched == MAX_EVENTS_PER_FLUSH && self.doc.inner().has_pending_events() {
                break;
            }
            let event = {
                let mut doc = self.doc.inner_mut();
                let Some(event) = doc.pop_pending_event() else {
                    doc.on_event_queue_drained();
                    return;
                };
                event
            };
            match event.source {
                EventDispatchSource::Input => self.dispatch_input_pointer_event(event),
                EventDispatchSource::UserAgent | EventDispatchSource::Script => {
                    self.dispatch_event(event)
                }
            }
        }

        #[cfg(feature = "tracing")]
        tracing::warn!(
            "Stopped dispatching events after {MAX_EVENTS_PER_FLUSH}: handlers keep queueing more"
        );
    }

    fn adjust_element_coords(
        &self,
        target: NodeId,
        coords: &PointerCoords,
        element: &mut Point<f32>,
    ) {
        if let Some(rect) = self.doc.inner().get_client_bounding_rect(target) {
            element.x = coords.client_x - rect.x as f32;
            element.y = coords.client_y - rect.y as f32;
        }
    }

    fn run_handler_event(
        &mut self,
        event: &mut DomEvent,
        initial_event_state: EventState,
    ) -> EventState {
        let chain = if event.bubbles {
            let doc = self.doc.inner();
            doc.node_chain(event.target)
        } else {
            vec![event.target]
        };

        match &mut event.data {
            DomEventData::PointerMove(data)
            | DomEventData::PointerDown(data)
            | DomEventData::PointerUp(data)
            | DomEventData::PointerCancel(data)
            | DomEventData::PointerEnter(data)
            | DomEventData::PointerLeave(data)
            | DomEventData::PointerOver(data)
            | DomEventData::PointerOut(data)
            | DomEventData::MouseMove(data)
            | DomEventData::MouseDown(data)
            | DomEventData::MouseUp(data)
            | DomEventData::MouseEnter(data)
            | DomEventData::MouseLeave(data)
            | DomEventData::MouseOver(data)
            | DomEventData::MouseOut(data)
            | DomEventData::TouchStart(data)
            | DomEventData::TouchEnd(data)
            | DomEventData::TouchMove(data)
            | DomEventData::TouchCancel(data)
            | DomEventData::Click(data)
            | DomEventData::AuxClick(data)
            | DomEventData::ContextMenu(data)
            | DomEventData::DoubleClick(data) => {
                self.adjust_element_coords(event.target, &data.coords, &mut data.element)
            }
            DomEventData::Wheel(data) => {
                self.adjust_element_coords(event.target, &data.coords, &mut data.element)
            }
            DomEventData::DragEnter(data)
            | DomEventData::DragOver(data)
            | DomEventData::DragLeave(data)
            | DomEventData::Drop(data) => {
                self.adjust_element_coords(event.target, &data.coords, &mut data.element)
            }
            _ => {}
        }

        let is_user_activation = event.is_trusted()
            && matches!(
                event.data,
                DomEventData::Click(_)
                    | DomEventData::KeyDown(_)
                    | DomEventData::PointerDown(_)
                    | DomEventData::PointerUp(_)
                    | DomEventData::MouseDown(_)
                    | DomEventData::MouseUp(_)
                    | DomEventData::TouchEnd(_)
            );
        let previous = std::mem::replace(
            &mut self.doc.inner_mut().has_user_activation,
            is_user_activation,
        );

        let mut event_state = initial_event_state;
        self.handler
            .handle_event(&chain, event, self.doc, &mut event_state);
        self.doc.inner_mut().has_user_activation = previous;

        event_state
    }

    fn dispatch_input_event(&mut self, target: NodeId, data: DomEventData, timestamp: Timestamp) {
        self.handle_dom_event(DomEvent::new(
            target,
            data,
            EventDispatchSource::Input,
            timestamp,
        ));
    }

    /// Hand an event to the document once its handlers have run. This happens for every
    /// event, including one whose default action was prevented: the document decides what,
    /// if anything, it still has to do with it.
    fn run_default_action(&mut self, event: &mut DomEvent, default_prevented: bool) {
        self.doc
            .inner_mut()
            .handle_dom_event(event, default_prevented);
    }
}

/// `preventDefault()` does nothing on an event that isn't cancelable
fn is_default_prevented(event: &DomEvent, event_state: &EventState) -> bool {
    event.cancelable && event_state.is_cancelled()
}
