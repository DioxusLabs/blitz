mod driver;
mod ime;
mod keyboard;
mod pointer;
mod queue;
mod wheel;

use crate::util::Point;
use blitz_traits::events::{
    BlitzDragOperation, DomEvent, DomEventData, PointerCoords, UiEvent, UiEventData,
};
pub use driver::{EventDriver, EventHandler, NoopEventHandler};
pub(crate) use ime::ImeComposition;
use keyboard::{KeyboardOrTextInputEvent, handle_before_input_event, handle_key_or_input_event};
pub use pointer::ToggledControl;
pub(crate) use pointer::{ClickOptions, DragMode};
use pointer::{
    handle_click, handle_pointerdown, handle_pointermove, handle_pointerup, record_pointerdown,
};
pub(crate) use queue::EventQueue;
pub(crate) use wheel::WheelGesture;

use wheel::handle_wheel;

use crate::BaseDocument;

fn adjust_coords_for_subdocument(
    coords: &mut PointerCoords,
    offset: Point<f32>,
    viewport_scroll: Point<f64>,
) {
    coords.client_x = coords.page_x - offset.x;
    coords.client_y = coords.page_y - offset.y;
    coords.page_x = coords.client_x + viewport_scroll.x as f32;
    coords.page_y = coords.client_y + viewport_scroll.y as f32;
}

fn map_dom_event_to_ui_event(
    event: &mut DomEvent,
    node_offset: Point<f32>,
    viewport_scroll: Point<f64>,
) -> Option<UiEvent> {
    // TODO: eliminate clone
    let data = match event.data.clone() {
        DomEventData::PointerMove(mut event) => {
            adjust_coords_for_subdocument(&mut event.coords, node_offset, viewport_scroll);
            Some(UiEventData::PointerMove(event))
        }
        DomEventData::PointerDown(mut event) => {
            adjust_coords_for_subdocument(&mut event.coords, node_offset, viewport_scroll);
            Some(UiEventData::PointerDown(event))
        }
        DomEventData::PointerUp(mut event) => {
            adjust_coords_for_subdocument(&mut event.coords, node_offset, viewport_scroll);
            Some(UiEventData::PointerUp(event))
        }
        DomEventData::PointerCancel(mut event) => {
            adjust_coords_for_subdocument(&mut event.coords, node_offset, viewport_scroll);
            Some(UiEventData::PointerCancel(event))
        }

        // The sub-document receives no further move events once the pointer
        // has left it, so the leave must be forwarded for it to end its hover
        DomEventData::PointerLeave(mut event) => {
            adjust_coords_for_subdocument(&mut event.coords, node_offset, viewport_scroll);
            Some(UiEventData::PointerLeave(event))
        }

        // Enter/over/out events will be recreated by sub-document's event driver
        // based move events
        DomEventData::PointerEnter(_) => None,
        DomEventData::GotPointerCapture(_) => None,
        DomEventData::LostPointerCapture(_) => None,
        DomEventData::PointerOver(_) => None,
        DomEventData::PointerOut(_) => None,

        // Mouse events will be recreated by sub-document's event driver
        // based pointer events
        DomEventData::MouseMove(_) => None,
        DomEventData::MouseDown(_) => None,
        DomEventData::MouseUp(_) => None,
        DomEventData::MouseEnter(_) => None,
        DomEventData::MouseLeave(_) => None,
        DomEventData::MouseOver(_) => None,
        DomEventData::MouseOut(_) => None,

        // Touch events will be recreated by sub-document's event driver
        // based pointer events
        DomEventData::TouchStart(_) => None,
        DomEventData::TouchMove(_) => None,
        DomEventData::TouchEnd(_) => None,
        DomEventData::TouchCancel(_) => None,

        DomEventData::KeyDown(data) => Some(UiEventData::KeyDown(data)),
        DomEventData::KeyUp(data) => Some(UiEventData::KeyUp(data)),
        DomEventData::Ime(data) => Some(UiEventData::Ime(data)),
        DomEventData::AppleStandardKeybinding(data) => {
            Some(UiEventData::AppleStandardKeybinding(data))
        }

        DomEventData::KeyPress(_) => None,
        DomEventData::Click(_) => None,
        DomEventData::AuxClick(_) => None,
        DomEventData::ContextMenu(_) => None,
        DomEventData::DoubleClick(_) => None,
        DomEventData::BeforeInput(_) => None,
        DomEventData::Copy(_) | DomEventData::Cut(_) | DomEventData::Paste(_) => None,
        DomEventData::Input(_)
        | DomEventData::Change(_)
        | DomEventData::Select(_)
        | DomEventData::SelectionChange
        | DomEventData::SelectStart => None,
        DomEventData::CompositionStart(_)
        | DomEventData::CompositionUpdate(_)
        | DomEventData::CompositionEnd(_) => None,
        DomEventData::Wheel(data) => Some(UiEventData::Wheel(data)),
        DomEventData::Scroll(_) => None,
        DomEventData::ScrollEnd(_) => None,
        DomEventData::AnimationStart(_) => None,
        DomEventData::AnimationIteration(_) => None,
        DomEventData::AnimationEnd(_) => None,
        DomEventData::AnimationCancel(_) => None,
        DomEventData::TransitionRun(_) => None,
        DomEventData::TransitionStart(_) => None,
        DomEventData::TransitionEnd(_) => None,
        DomEventData::TransitionCancel(_) => None,
        DomEventData::Resize(_)
        | DomEventData::WindowResize(_)
        | DomEventData::WindowFocus
        | DomEventData::WindowBlur => None,
        DomEventData::Focus(_) => None,
        DomEventData::Blur(_) => None,
        DomEventData::FocusIn(_) => None,
        DomEventData::FocusOut(_) => None,
        DomEventData::Submit(_) | DomEventData::Reset(_) => None,
        DomEventData::Load | DomEventData::Error => None,

        // `dragenter` will be recreated by the sub-document's event driver from
        // `DragOver` events
        DomEventData::DragEnter(_) => None,
        DomEventData::DragOver(mut event) => {
            adjust_coords_for_subdocument(&mut event.coords, node_offset, viewport_scroll);
            Some(UiEventData::DragOver(event))
        }
        // The sub-document receives no further drag events once the drag has left it,
        // so the leave must be forwarded for it to end the drag
        DomEventData::DragLeave(mut event) => {
            adjust_coords_for_subdocument(&mut event.coords, node_offset, viewport_scroll);
            Some(UiEventData::DragLeave(event))
        }
        DomEventData::Drop(mut event) => {
            adjust_coords_for_subdocument(&mut event.coords, node_offset, viewport_scroll);
            Some(UiEventData::Drop(event))
        }
    }?;
    Some(UiEvent::new(data, event.timestamp))
}

/// Queue a double-click event if this is the second click in quick succession (`click_count`
/// was already computed in `handle_pointerdown`). Clicks from script don't count.
pub(crate) fn queue_double_click(doc: &mut BaseDocument, event: &DomEvent) {
    if let DomEventData::Click(click) = &event.data
        && event.is_trusted()
        && doc.click_count == 2
    {
        let double_click = DomEventData::DoubleClick(click.clone());
        doc.queue_ua_event(event.target, double_click, event.timestamp);
    }
}

pub(crate) fn handle_dom_event(
    doc: &mut BaseDocument,
    event: &mut DomEvent,
    default_prevented: bool,
) {
    // `dragleave` can't be cancelled
    let default_prevented = default_prevented && !matches!(event.data, DomEventData::DragLeave(_));

    if default_prevented {
        // What the document still has to do with an event whose default action was
        // prevented: follow the input, without applying its effects.
        match &event.data {
            // A scroll gesture has to see each of its events to know where it starts and ends.
            DomEventData::Wheel(data) => {
                doc.wheel_gesture.track(data, event.timestamp);
            }
            // The pointer has pressed or lifted whether or not the page wanted the default
            // action.
            DomEventData::PointerDown(data) => {
                record_pointerdown(doc, data, event.timestamp);
            }
            DomEventData::PointerUp(data) => {
                handle_pointerup(doc, event.target, data, true, event.timestamp);
            }
            DomEventData::SelectStart
                if event.is_trusted()
                    && matches!(doc.drag_mode, DragMode::PendingSelection { .. })
                    && doc.mousedown_node_id == Some(event.target) =>
            {
                doc.drag_mode = DragMode::SelectionCancelled;
            }
            // Cancelling `dragover` accepts the drop, with the `dropEffect` the event
            // was left with if that is an operation the source allows
            DomEventData::DragOver(data) => {
                let mut data_transfer = data.data_transfer_mut();
                let drop_effect = data_transfer.allowed_drop_effect();
                data_transfer.set_drop_effect(drop_effect);
            }
            DomEventData::Copy(_) | DomEventData::Cut(_) => {
                doc.handle_clipboard_event(event, true);
            }
            DomEventData::BeforeInput(data) if event.is_trusted() => {
                handle_before_input_event(doc, event.target, data, event.timestamp, true);
            }
            _ => {}
        }
        return;
    }

    let target_node_id = event.target;
    let node = &mut doc.nodes[target_node_id];
    let pos = node.absolute_position(0.0, 0.0);

    // Whether this event can move the caret/selection (or change the text) of a text input,
    // in which case we need to update the input's scroll offset afterwards.
    let may_move_text_input_caret = match &event.data {
        DomEventData::KeyDown(_)
        | DomEventData::KeyPress(_)
        | DomEventData::BeforeInput(_)
        | DomEventData::AppleStandardKeybinding(_)
        | DomEventData::Ime(_)
        | DomEventData::Click(_) => true,
        DomEventData::PointerDown(event) | DomEventData::PointerMove(event) => {
            !event.buttons.is_empty()
        }
        _ => false,
    };

    // Handle event forwarding for sub-document
    if let Some(sub_doc) = node.subdoc_mut() {
        let viewport_scroll = sub_doc.inner().viewport_scroll();

        let set_focus = matches!(
            &event.data,
            DomEventData::PointerDown(_) | DomEventData::PointerUp(_)
        );
        let ui_event = map_dom_event_to_ui_event(event, pos, viewport_scroll);

        if let Some(ui_event) = ui_event {
            sub_doc.handle_ui_event(ui_event);
        }

        if set_focus {
            doc.set_focus_to_at(target_node_id, event.timestamp);
        }

        return;
    }

    // Handle event forwarding for custom widget
    #[cfg(feature = "custom-widget")]
    if let Some(widget_data) = node
        .element_data_mut()
        .and_then(|el| el.custom_widget_data_mut())
    {
        let set_focus = matches!(
            &event.data,
            DomEventData::PointerDown(_) | DomEventData::PointerUp(_)
        );
        let viewport_scroll = Point { x: 0.0, y: 0.0 };
        let ui_event = map_dom_event_to_ui_event(event, pos, viewport_scroll);

        // A widget accepts a drop by setting the `dropEffect` of a `DragOver` event
        if let Some(UiEventData::DragOver(event)) = ui_event.as_ref().map(|event| &event.data) {
            event
                .data_transfer_mut()
                .set_drop_effect(BlitzDragOperation::None);
        }

        if let Some(ui_event) = &ui_event {
            widget_data.widget.handle_event(ui_event);
        }

        if let Some(UiEventData::DragOver(event)) = ui_event.as_ref().map(|event| &event.data) {
            let mut data_transfer = event.data_transfer_mut();
            let drop_effect = data_transfer.allowed_drop_effect();
            data_transfer.set_drop_effect(drop_effect);
        }

        if set_focus {
            doc.set_focus_to_at(target_node_id, event.timestamp);
        }

        return;
    }

    let timestamp = event.timestamp;
    match &event.data {
        DomEventData::PointerMove(event) => {
            let changed = handle_pointermove(doc, target_node_id, event, timestamp);
            if changed {
                doc.shell_provider.request_redraw();
            }
        }
        DomEventData::MouseMove(_) => {
            // Do nothing (handled in PointerMove)
        }
        DomEventData::PointerDown(event) => {
            record_pointerdown(doc, event, timestamp);
            handle_pointerdown(doc, target_node_id, event, timestamp);
        }
        DomEventData::MouseDown(_) => {
            // Do nothing (handled in PointerDown)
        }
        DomEventData::PointerUp(event) => {
            handle_pointerup(doc, target_node_id, event, false, timestamp);
        }
        DomEventData::MouseUp(_) => {
            // Do nothing (handled in PointerUp)
        }
        DomEventData::PointerCancel(_) => {
            // Do nothing (active state is reset in the event driver)
        }
        DomEventData::Click(click) => {
            let options = ClickOptions {
                is_trusted: event.is_trusted(),
                bubbles: event.bubbles,
            };
            handle_click(doc, target_node_id, click, options, timestamp);

            queue_double_click(doc, event);
        }
        DomEventData::KeyDown(event) => {
            handle_key_or_input_event(
                doc,
                target_node_id,
                KeyboardOrTextInputEvent::KeyDown(event.clone()),
                timestamp,
            );
        }
        DomEventData::KeyPress(event) => {
            handle_key_or_input_event(
                doc,
                target_node_id,
                KeyboardOrTextInputEvent::KeyPress(event.clone()),
                timestamp,
            );
        }
        DomEventData::KeyUp(_) => {
            // Do nothing (no default action)
        }
        DomEventData::AppleStandardKeybinding(event) => {
            handle_key_or_input_event(
                doc,
                target_node_id,
                KeyboardOrTextInputEvent::AppleStandardKeyBinding(event.clone()),
                timestamp,
            );
        }
        DomEventData::Ime(event) => {
            doc.handle_ime_event(event.clone(), timestamp);
        }
        DomEventData::BeforeInput(before_input) => {
            if event.is_trusted() {
                handle_before_input_event(doc, target_node_id, before_input, timestamp, false);
            }
        }
        DomEventData::Copy(_) | DomEventData::Cut(_) | DomEventData::Paste(_) => {
            doc.handle_clipboard_event(event, false);
        }
        DomEventData::Input(_)
        | DomEventData::Change(_)
        | DomEventData::Select(_)
        | DomEventData::SelectionChange
        | DomEventData::Load
        | DomEventData::Error
        | DomEventData::CompositionStart(_)
        | DomEventData::CompositionUpdate(_)
        | DomEventData::CompositionEnd(_) => {
            // Do nothing (no default action)
        }
        DomEventData::ContextMenu(_) => {
            // TODO: Open context menu
        }
        DomEventData::AuxClick(_) | DomEventData::DoubleClick(_) => {
            // Do nothing (no default action)
        }
        DomEventData::GotPointerCapture(_) | DomEventData::LostPointerCapture(_) => {
            // Do nothing
        }
        DomEventData::PointerEnter(_) => {
            // Do nothing (no default action)
        }
        DomEventData::PointerLeave(_) => {
            // Do nothing (no default action)
        }
        DomEventData::PointerOver(_) => {
            // Do nothing (no default action)
        }
        DomEventData::PointerOut(_) => {
            // Do nothing (no default action)
        }
        DomEventData::MouseEnter(_) => {
            // Do nothing (no default action)
        }
        DomEventData::MouseLeave(_) => {
            // Do nothing (no default action)
        }
        DomEventData::MouseOver(_) => {
            // Do nothing (no default action)
        }
        DomEventData::MouseOut(_) => {
            // Do nothing (no default action)
        }
        DomEventData::TouchStart(_) => {
            // Do nothing (default action handled via PointerDown)
        }
        DomEventData::TouchMove(_) => {
            // Do nothing (default action handled via PointerMove)
        }
        DomEventData::TouchEnd(_) => {
            // Do nothing (default action handled via PointerUp)
        }
        DomEventData::TouchCancel(_) => {
            // Do nothing (default action handled via PointerCancel)
        }
        DomEventData::Scroll(_) | DomEventData::ScrollEnd(_) => {
            // Handled elsewhere
        }
        DomEventData::Resize(_)
        | DomEventData::WindowResize(_)
        | DomEventData::WindowFocus
        | DomEventData::WindowBlur => {
            // Do nothing (no default action)
        }
        DomEventData::AnimationStart(_)
        | DomEventData::AnimationIteration(_)
        | DomEventData::AnimationEnd(_)
        | DomEventData::AnimationCancel(_)
        | DomEventData::TransitionRun(_)
        | DomEventData::TransitionStart(_)
        | DomEventData::TransitionEnd(_)
        | DomEventData::TransitionCancel(_) => {
            // Do nothing (no default action)
        }
        DomEventData::Wheel(event) => {
            handle_wheel(doc, target_node_id, event.clone(), timestamp);
        }
        DomEventData::Focus(_) => {
            // Do nothing (no default action)
        }
        DomEventData::Blur(_) => {
            // Do nothing (no default action)
        }
        DomEventData::FocusIn(_) => {
            // Do nothing (no default action)
        }
        DomEventData::FocusOut(_) => {
            // Do nothing (no default action)
        }
        DomEventData::Submit(data) => {
            doc.submit_form(target_node_id, data.submitter.unwrap_or(target_node_id));
        }
        DomEventData::SelectStart => {
            if event.is_trusted()
                && let DragMode::PendingSelection { x, y } = doc.drag_mode
                && doc.mousedown_node_id == Some(target_node_id)
            {
                doc.drag_mode = DragMode::Selecting;
                doc.extend_text_selection_to_point(x, y);
            }
        }
        DomEventData::Reset(_) => {
            doc.reset_form(target_node_id);
        }
        DomEventData::DragEnter(_) => {
            // Do nothing (no default action)
        }
        DomEventData::DragLeave(_) => {
            // Do nothing (no default action)
        }
        // A `dragover` or `drop` that no handler cancelled rejects the drop
        // TODO: accept text dropped on a text input
        DomEventData::DragOver(event) | DomEventData::Drop(event) => {
            event
                .data_transfer_mut()
                .set_drop_effect(BlitzDragOperation::None);
        }
    }

    // Keep the focused text input scrolled so that its caret stays visible. Keyboard/IME events
    // target the focused input, and pointer events that hit a text input focus it, so the
    // focused node is the input whose caret may have moved.
    if may_move_text_input_caret {
        if let Some(focus_id) = doc.focus_node_id {
            doc.clamp_text_input_scroll(focus_id);
        }
    }
}
