use crate::{BaseDocument, node::GeneratedTextInputEvent, util::ACTION_MOD};
use blitz_traits::node_id::NodeId;
use blitz_traits::{
    SmolStr,
    events::{BlitzBeforeInputEvent, BlitzInputEvent, BlitzInputType, BlitzKeyEvent, DomEventData},
    time::Timestamp,
};
use keyboard_types::{Key, Modifiers, NamedKey};
use markup5ever::local_name;

pub(super) enum KeyboardOrTextInputEvent {
    KeyDown(BlitzKeyEvent),
    KeyPress(BlitzKeyEvent),
    AppleStandardKeyBinding(SmolStr),
}

pub(crate) fn handle_key_or_input_event(
    doc: &mut BaseDocument,
    target: NodeId,
    event: KeyboardOrTextInputEvent,
    timestamp: Timestamp,
) {
    if let KeyboardOrTextInputEvent::KeyDown(event) = &event {
        if event.key == Key::Named(NamedKey::Tab) {
            let backwards = event.modifiers.contains(Modifiers::SHIFT);
            if backwards {
                doc.focus_prev_node_at(timestamp);
            } else {
                doc.focus_next_node_at(timestamp);
            }
            return;
        }

        // Handle copy (Ctrl+C/Cmd+C) for text selection when no text input is focused
        if event.state.is_pressed() {
            let action_mod = event.modifiers.contains(ACTION_MOD);
            if action_mod {
                if let Key::Character(c) = &event.key {
                    if c.to_lowercase() == "c" {
                        // Check if we have a text selection (and no focused text input)
                        let has_focused_text_input = doc.focus_node_id.is_some_and(|id| {
                            doc.get_node(id)
                                .and_then(|n| n.element_data())
                                .is_some_and(|e| e.text_input_data().is_some())
                        });

                        if !has_focused_text_input {
                            if let Some(text) = doc.get_selected_text() {
                                let _ = doc.shell_provider.set_clipboard_text(text);
                                return;
                            }
                        }
                    }
                }
            }
        }

        // Text insertion is the default action of the `keypress` event
        if event.generates_keypress() {
            doc.queue_ua_event(target, DomEventData::KeyPress(event.clone()), timestamp);
            return;
        }
    }

    if let Some(node_id) = doc.focus_node_id {
        if target != node_id {
            return;
        }

        let node = &mut doc.nodes[node_id];
        let Some(element_data) = node.element_data_mut() else {
            return;
        };

        if let Some(input_data) = element_data.text_input_data_mut() {
            let previous_selection = input_data.selection_endpoints();
            let generated_event = match event {
                KeyboardOrTextInputEvent::KeyDown(blitz_key_event) => input_data
                    .apply_keydown_event(
                        &mut doc.font_ctx.lock().unwrap(),
                        &mut doc.layout_ctx,
                        &*doc.shell_provider,
                        blitz_key_event,
                    ),
                KeyboardOrTextInputEvent::KeyPress(blitz_key_event) => {
                    input_data.apply_keypress_event(blitz_key_event)
                }
                KeyboardOrTextInputEvent::AppleStandardKeyBinding(command) => input_data
                    .apply_apple_standard_keybinding(
                        &mut doc.font_ctx.lock().unwrap(),
                        &mut doc.layout_ctx,
                        &command,
                    ),
            };

            if let Some(generated_event) = generated_event {
                if matches!(generated_event, GeneratedTextInputEvent::Select)
                    && let Some(selection) = input_data.selection_change(previous_selection)
                {
                    doc.queue_ua_event(node_id, DomEventData::Select(selection), timestamp);
                }
                doc.apply_generated_text_input_event(node_id, generated_event, timestamp);
            }
        }
    }
}

pub(crate) fn handle_before_input_event(
    doc: &mut BaseDocument,
    target: NodeId,
    event: &BlitzBeforeInputEvent,
    timestamp: Timestamp,
) {
    let Some(node) = doc.nodes.get_mut(target) else {
        return;
    };
    let Some(input_data) = node
        .element_data_mut()
        .and_then(|el| el.text_input_data_mut())
    else {
        return;
    };

    let generated_event = input_data.apply_before_input_event(
        &mut doc.font_ctx.lock().unwrap(),
        &mut doc.layout_ctx,
        &*doc.shell_provider,
        event,
    );
    if let Some(generated_event) = generated_event {
        doc.apply_generated_text_input_event(target, generated_event, timestamp);
    }
}

pub(crate) fn handle_paste_event(doc: &mut BaseDocument, text: String, timestamp: Timestamp) {
    let Some(node_id) = doc.focus_node_id else {
        return;
    };
    let Some(input_data) = doc
        .nodes
        .get(node_id)
        .and_then(|node| node.element_data())
        .and_then(|el| el.text_input_data())
    else {
        return;
    };

    let before_input = input_data.before_input_event(
        BlitzInputType::InsertFromPaste,
        Some(SmolStr::from(text)),
        false,
    );
    doc.queue_ua_event(node_id, DomEventData::BeforeInput(before_input), timestamp);
}

impl BaseDocument {
    pub(crate) fn apply_generated_text_input_event(
        &mut self,
        node_id: NodeId,
        event: GeneratedTextInputEvent,
        timestamp: Timestamp,
    ) {
        let node = &mut self.nodes[node_id];
        let element_data = node
            .element_data_mut()
            .expect("apply_generated_text_input_event called on a node that is not an element");
        let input_data = element_data
            .text_input_data_mut()
            .expect("apply_generated_text_input_event called on a node that is not a text input");

        match event {
            GeneratedTextInputEvent::BeforeInput(before_input) => {
                self.queue_ua_event(node_id, DomEventData::BeforeInput(before_input), timestamp);
            }
            GeneratedTextInputEvent::Input => {
                let value = input_data.editor.raw_text().to_string();
                self.queue_ua_event(
                    node_id,
                    DomEventData::Input(BlitzInputEvent { value }),
                    timestamp,
                );
                self.shell_provider.request_redraw();
            }
            GeneratedTextInputEvent::Select | GeneratedTextInputEvent::PreEditChange => {
                self.shell_provider.request_redraw();
            }
            GeneratedTextInputEvent::Submit => {
                self.commit_focused_input_change(node_id, timestamp);
                implicit_form_submission(self, node_id, timestamp);
            }
        }
    }
}

/// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#field-that-blocks-implicit-submission
fn implicit_form_submission(doc: &mut BaseDocument, text_target: NodeId, timestamp: Timestamp) {
    let Some(form_owner_id) = doc.controls_to_form.get(&text_target).copied() else {
        return;
    };
    if doc
        .controls_to_form
        .iter()
        .filter(|(_control_id, form_id)| **form_id == form_owner_id)
        .filter_map(|(control_id, _)| doc.nodes[*control_id].element_data())
        .filter(|element_data| {
            element_data.attr(local_name!("type")).is_some_and(|t| {
                matches!(
                    t,
                    "text"
                        | "search"
                        | "email"
                        | "url"
                        | "tel"
                        | "password"
                        | "date"
                        | "month"
                        | "week"
                        | "time"
                        | "datetime-local"
                        | "number"
                )
            })
        })
        .count()
        > 1
    {
        return;
    }

    doc.queue_submit_form(form_owner_id, None, timestamp);
}
