use crate::{BaseDocument, node::GeneratedTextInputEvent, util::ACTION_MOD};
use blitz_traits::node_id::NodeId;
use blitz_traits::{
    SmolStr,
    events::{BlitzInputEvent, BlitzKeyEvent, DomEventData},
};
use keyboard_types::{Key, Modifiers, NamedKey};
use markup5ever::local_name;

pub(super) enum KeyboardOrTextInputEvent {
    KeyPress(BlitzKeyEvent),
    AppleStandardKeyBinding(SmolStr),
}

pub(crate) fn handle_key_or_input_event(
    doc: &mut BaseDocument,
    target: NodeId,
    event: KeyboardOrTextInputEvent,
) {
    if let KeyboardOrTextInputEvent::KeyPress(event) = &event {
        if event.key == Key::Named(NamedKey::Tab) {
            let backwards = event.modifiers.contains(Modifiers::SHIFT);
            if backwards {
                doc.focus_prev_node();
            } else {
                doc.focus_next_node();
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
    }

    if let Some(node_id) = doc.focus_node_id {
        if target != node_id {
            return;
        }

        if let KeyboardOrTextInputEvent::KeyPress(event) = &event {
            if handle_activation_keydown(doc, node_id, event) {
                return;
            }
        }

        let node = &mut doc.nodes[node_id];
        let Some(element_data) = node.element_data_mut() else {
            return;
        };

        if let Some(input_data) = element_data.text_input_data_mut() {
            let generated_event = match event {
                KeyboardOrTextInputEvent::KeyPress(blitz_key_event) => input_data
                    .apply_keypress_event(
                        &mut doc.font_ctx.lock().unwrap(),
                        &mut doc.layout_ctx,
                        &*doc.shell_provider,
                        blitz_key_event,
                    ),
                KeyboardOrTextInputEvent::AppleStandardKeyBinding(command) => input_data
                    .apply_apple_standard_keybinding(
                        &mut doc.font_ctx.lock().unwrap(),
                        &mut doc.layout_ctx,
                        &*doc.shell_provider,
                        &command,
                    ),
            };

            if let Some(generated_event) = generated_event {
                doc.apply_generated_text_input_event(node_id, generated_event);
            }
        }
    }
}

/// The keys that activate a focused element, as browsers do it: Enter on keydown, Space on
/// keyup (once the keydown armed it). Activation dispatches a click, whose default action
/// does the rest (submitting, toggling a checkbox, opening a `<details>`, following a link).
struct ActivationKeys {
    enter: bool,
    space: bool,
}

fn activation_keys(doc: &BaseDocument, node_id: NodeId) -> ActivationKeys {
    const NONE: ActivationKeys = ActivationKeys {
        enter: false,
        space: false,
    };
    const BOTH: ActivationKeys = ActivationKeys {
        enter: true,
        space: true,
    };

    let Some(el) = doc.get_node(node_id).and_then(|node| node.element_data()) else {
        return NONE;
    };
    // A text input needs its keys, whatever its `type` attribute says
    if el.text_input_data().is_some() {
        return NONE;
    }
    if el.can_be_disabled() && el.has_attr(local_name!("disabled")) {
        return NONE;
    }

    match el.name.local {
        local_name!("button") | local_name!("summary") => BOTH,
        local_name!("input") => match el.attr(local_name!("type")) {
            Some("submit" | "reset" | "button" | "image") => BOTH,
            Some("checkbox" | "radio") => ActivationKeys {
                enter: false,
                space: true,
            },
            _ => NONE,
        },
        _ if el.is_link() => ActivationKeys {
            enter: true,
            space: false,
        },
        _ => NONE,
    }
}

fn is_space(event: &BlitzKeyEvent) -> bool {
    matches!(&event.key, Key::Character(c) if c == " ")
}

fn dispatch_activation_click(doc: &mut BaseDocument, node_id: NodeId, mods: Modifiers) {
    // A key press ends any run of mouse clicks, so this click can't make a `dblclick`
    doc.click_count = 0;
    let click = doc.nodes[node_id].synthetic_click_event(mods);
    doc.queue_ua_event(node_id, click);
}

/// Returns whether the keydown was used to activate the focused element
fn handle_activation_keydown(
    doc: &mut BaseDocument,
    node_id: NodeId,
    event: &BlitzKeyEvent,
) -> bool {
    if !event.state.is_pressed() || event.is_composing {
        return false;
    }

    let keys = activation_keys(doc, node_id);
    if keys.enter && event.key == Key::Named(NamedKey::Enter) {
        dispatch_activation_click(doc, node_id, event.modifiers);
        return true;
    }
    if keys.space && is_space(event) {
        doc.space_activation_target = Some(node_id);
        return true;
    }
    false
}

/// Releasing Space ends the press armed by its keydown, which activates the element unless
/// the keyup was cancelled
pub(crate) fn handle_keyup(
    doc: &mut BaseDocument,
    target: NodeId,
    event: &BlitzKeyEvent,
    default_prevented: bool,
) {
    if !is_space(event) {
        return;
    }

    // Only the element that saw the Space keydown, and kept the focus since, is activated
    let armed = doc.space_activation_target.take();
    if !default_prevented && armed == Some(target) && doc.focus_node_id == Some(target) {
        dispatch_activation_click(doc, target, event.modifiers);
    }
}

impl BaseDocument {
    pub(crate) fn apply_generated_text_input_event(
        &mut self,
        node_id: NodeId,
        event: GeneratedTextInputEvent,
    ) {
        let node = &mut self.nodes[node_id];
        let element_data = node
            .element_data_mut()
            .expect("apply_generated_text_input_event called on a node that is not an element");
        let input_data = element_data
            .text_input_data_mut()
            .expect("apply_generated_text_input_event called on a node that is not a text input");

        match event {
            GeneratedTextInputEvent::Input => {
                let value = input_data.editor.raw_text().to_string();
                self.queue_ua_event(node_id, DomEventData::Input(BlitzInputEvent { value }));
                self.shell_provider.request_redraw();
            }
            GeneratedTextInputEvent::Select | GeneratedTextInputEvent::PreEditChange => {
                self.shell_provider.request_redraw();
            }
            GeneratedTextInputEvent::Submit => {
                // TODO: Generate submit event that can be handled by script
                implicit_form_submission(self, node_id);
            }
        }
    }
}

/// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#field-that-blocks-implicit-submission
fn implicit_form_submission(doc: &BaseDocument, text_target: NodeId) {
    let Some(form_owner_id) = doc.controls_to_form.get(&text_target) else {
        return;
    };
    if doc
        .controls_to_form
        .iter()
        .filter(|(_control_id, form_id)| *form_id == form_owner_id)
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

    doc.submit_form(*form_owner_id, *form_owner_id);
}
