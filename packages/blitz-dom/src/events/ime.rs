use blitz_traits::{
    SmolStr,
    events::{
        BlitzBeforeInputEvent, BlitzCompositionEvent, BlitzImeEvent, BlitzInputType, DomEventData,
    },
    node_id::NodeId,
    time::Timestamp,
};
use smallvec::SmallVec;

use crate::{BaseDocument, node::GeneratedTextInputEvent};

#[derive(PartialEq, Eq)]
enum CompositionState {
    Composing,
    // An empty preedit may precede a commit or cancel the current composition.
    PendingEnd,
}

pub(crate) struct ImeComposition {
    target: NodeId,
    state: CompositionState,
    last_data: SmolStr,
}

impl BaseDocument {
    pub(super) fn is_composing_node(&self, target: NodeId) -> bool {
        self.ime_composition
            .as_ref()
            .is_some_and(|ime| ime.target == target)
    }

    pub(crate) fn reset_ime_composition(&mut self, target: NodeId) -> bool {
        if !self.is_composing_node(target) {
            return false;
        }
        self.ime_composition = None;
        self.with_text_input(target, |mut driver| driver.clear_compose());
        true
    }

    pub(crate) fn cancel_ime_composition(&mut self, target: NodeId, timestamp: Timestamp) {
        if self.reset_ime_composition(target) {
            self.queue_composition_end(target, SmolStr::default(), timestamp);
        }
    }

    pub(super) fn finish_pending_composition(&mut self, target: NodeId, timestamp: Timestamp) {
        if self
            .ime_composition
            .as_ref()
            .is_some_and(|ime| ime.target == target && ime.state == CompositionState::PendingEnd)
        {
            self.ime_composition = None;
            self.queue_composition_end(target, SmolStr::default(), timestamp);
        }
    }

    pub(super) fn finish_ime_commit(
        &mut self,
        target: NodeId,
        event: &BlitzBeforeInputEvent,
        timestamp: Timestamp,
    ) {
        if event.input_type == BlitzInputType::InsertCompositionText
            && self.is_composing_node(target)
        {
            self.ime_composition = None;
            self.queue_composition_end(target, event.data.clone().unwrap_or_default(), timestamp);
        }
    }

    fn queue_composition_end(&mut self, target: NodeId, data: SmolStr, timestamp: Timestamp) {
        self.queue_ua_event(
            target,
            DomEventData::CompositionEnd(BlitzCompositionEvent { data }),
            timestamp,
        );
    }

    pub(super) fn handle_ime_event(&mut self, event: BlitzImeEvent, timestamp: Timestamp) {
        let Some(target) = self.focus_node_id else {
            return;
        };
        let has_text_input = self
            .nodes
            .get(target)
            .and_then(|node| node.element_data())
            .and_then(|element| element.text_input_data())
            .is_some();
        if has_text_input {
            for event in self.apply_ime_event(target, event) {
                self.apply_generated_text_input_event(target, event, timestamp);
            }
        } else if self
            .nodes
            .get(target)
            .is_some_and(crate::Node::is_contenteditable)
        {
            for dom_event in self.apply_contenteditable_ime_event(target, event) {
                self.queue_ua_event(target, dom_event, timestamp);
            }
        }
    }

    fn apply_contenteditable_ime_event(
        &mut self,
        target: NodeId,
        event: BlitzImeEvent,
    ) -> SmallVec<[DomEventData; 4]> {
        let mut events = SmallVec::new();
        let composition = self
            .ime_composition
            .as_mut()
            .filter(|ime| ime.target == target);
        match event {
            BlitzImeEvent::Enabled | BlitzImeEvent::DeleteSurrounding { .. } => {}
            BlitzImeEvent::Disabled => {
                if composition.is_some() {
                    self.ime_composition = None;
                    events.push(DomEventData::CompositionEnd(BlitzCompositionEvent {
                        data: SmolStr::default(),
                    }));
                }
            }
            BlitzImeEvent::Commit(text) => {
                let data = SmolStr::from(text);
                let is_composing = composition.is_some();
                let input_type = if let Some(ime) = composition {
                    if ime.last_data != data {
                        ime.last_data = data.clone();
                        events.push(DomEventData::CompositionUpdate(BlitzCompositionEvent {
                            data: data.clone(),
                        }));
                    }
                    BlitzInputType::InsertCompositionText
                } else {
                    BlitzInputType::InsertText
                };
                events.push(DomEventData::BeforeInput(BlitzBeforeInputEvent {
                    input_type,
                    data: Some(data),
                    is_composing,
                }));
            }
            BlitzImeEvent::Preedit(text, _cursor) => {
                if text.is_empty() {
                    if let Some(ime) = composition {
                        ime.state = CompositionState::PendingEnd;
                    }
                } else {
                    let data = SmolStr::from(text);
                    match composition {
                        Some(ime) if ime.state == CompositionState::Composing => {
                            if ime.last_data != data {
                                ime.last_data = data.clone();
                                events.push(DomEventData::CompositionUpdate(
                                    BlitzCompositionEvent { data },
                                ));
                            }
                        }
                        previous => {
                            if previous.is_some() {
                                events.push(DomEventData::CompositionEnd(BlitzCompositionEvent {
                                    data: SmolStr::default(),
                                }));
                            }
                            self.ime_composition = Some(ImeComposition {
                                target,
                                state: CompositionState::Composing,
                                last_data: data.clone(),
                            });
                            events.push(DomEventData::CompositionStart(BlitzCompositionEvent {
                                data: SmolStr::default(),
                            }));
                            events.push(DomEventData::CompositionUpdate(BlitzCompositionEvent {
                                data,
                            }));
                        }
                    }
                }
            }
        }
        #[cfg(feature = "tracing")]
        tracing::debug!(node_id = ?target, "Sent contenteditable ime event");
        events
    }

    fn apply_ime_event(
        &mut self,
        target: NodeId,
        event: BlitzImeEvent,
    ) -> SmallVec<[GeneratedTextInputEvent; 4]> {
        let mut events = SmallVec::new();
        let Some(input) = self
            .nodes
            .get_mut(target)
            .and_then(|node| node.element_data_mut())
            .and_then(|element| element.text_input_data_mut())
        else {
            return events;
        };
        let previous = input.selection_endpoints();
        let composition = self
            .ime_composition
            .as_mut()
            .filter(|ime| ime.target == target);
        match event {
            BlitzImeEvent::Enabled | BlitzImeEvent::DeleteSurrounding { .. } => {}
            BlitzImeEvent::Disabled => {
                input
                    .editor
                    .driver(&mut self.font_ctx.lock().unwrap(), &mut self.layout_ctx)
                    .clear_compose();
                if composition.is_some() {
                    self.ime_composition = None;
                    events.push(GeneratedTextInputEvent::CompositionEnd(SmolStr::default()));
                }
                events.push(GeneratedTextInputEvent::PreEditChange);
            }
            BlitzImeEvent::Commit(text) => {
                let data = SmolStr::from(text);
                let is_composing = composition.is_some();
                let input_type = if let Some(ime) = composition {
                    if ime.last_data != data {
                        ime.last_data = data.clone();
                        events.push(GeneratedTextInputEvent::CompositionUpdate(data.clone()));
                    }
                    BlitzInputType::InsertCompositionText
                } else {
                    BlitzInputType::InsertText
                };
                events.push(GeneratedTextInputEvent::BeforeInput(
                    input.before_input_event(input_type, Some(data), is_composing),
                ));
            }
            BlitzImeEvent::Preedit(text, cursor) => {
                let mut font_ctx = self.font_ctx.lock().unwrap();
                let mut driver = input.editor.driver(&mut font_ctx, &mut self.layout_ctx);
                if text.is_empty() {
                    driver.clear_compose();
                    if let Some(ime) = composition {
                        ime.state = CompositionState::PendingEnd;
                    }
                } else {
                    driver.set_compose(&text, cursor);
                    let data = SmolStr::from(text);
                    match composition {
                        Some(ime) if ime.state == CompositionState::Composing => {
                            if ime.last_data != data {
                                ime.last_data = data.clone();
                                events.push(GeneratedTextInputEvent::CompositionUpdate(data));
                            }
                        }
                        previous => {
                            if previous.is_some() {
                                events.push(GeneratedTextInputEvent::CompositionEnd(
                                    SmolStr::default(),
                                ));
                            }
                            self.ime_composition = Some(ImeComposition {
                                target,
                                state: CompositionState::Composing,
                                last_data: data.clone(),
                            });
                            events.push(GeneratedTextInputEvent::CompositionStart);
                            events.push(GeneratedTextInputEvent::CompositionUpdate(data));
                        }
                    }
                }
                events.push(GeneratedTextInputEvent::PreEditChange);
            }
        }
        #[cfg(feature = "tracing")]
        tracing::debug!(node_id = ?target, "Sent ime event");
        if input.selection_endpoints() != previous {
            events.push(GeneratedTextInputEvent::SelectionChange);
        }
        events
    }
}
