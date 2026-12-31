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
    // The composition is being committed, or had an empty preedit, which may precede a commit
    // or cancel it.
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

    /// End `target`'s composition as it loses focus, keeping the composed text as browsers do.
    ///
    /// `beforeinput` isn't fired as the text has to be inserted before focus moves, so the
    /// insertion can't wait for (or be cancelled by) an event handler. The editor of a
    /// `contenteditable` element has to insert the text from `compositionend` in this case.
    pub(crate) fn commit_ime_composition(&mut self, target: NodeId, timestamp: Timestamp) {
        let Some(ime) = self.ime_composition.take_if(|ime| ime.target == target) else {
            return;
        };
        if ime.state == CompositionState::PendingEnd {
            self.with_text_input(target, |mut driver| driver.clear_compose());
            self.queue_composition_end(target, SmolStr::default(), timestamp);
            return;
        }
        let data = ime.last_data;
        if let Some(input) = self
            .nodes
            .get_mut(target)
            .and_then(|node| node.element_data_mut())
            .and_then(|element| element.text_input_data_mut())
        {
            let event = input.before_input_event(
                BlitzInputType::InsertCompositionText,
                Some(data.clone()),
                true,
            );
            let generated = input.apply_before_input_event(
                &mut self.font_ctx.lock().unwrap(),
                &mut self.layout_ctx,
                &event,
            );
            if let Some(generated) = generated {
                self.apply_generated_text_input_event(target, generated, timestamp);
            }
        }
        self.queue_composition_end(target, data, timestamp);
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
        for event in self.apply_ime_event(target, event) {
            self.apply_generated_text_input_event(target, event, timestamp);
        }
    }

    /// Update the composition state (and `target`'s editor, if it is a text input) for an IME
    /// event. A `contenteditable` element only gets the events: its editor applies the text.
    fn apply_ime_event(
        &mut self,
        target: NodeId,
        event: BlitzImeEvent,
    ) -> SmallVec<[GeneratedTextInputEvent; 4]> {
        let mut events = SmallVec::new();
        let Some(node) = self
            .nodes
            .get_mut(target)
            .filter(|node| node.supports_ime())
        else {
            return events;
        };
        let mut input = node
            .element_data_mut()
            .and_then(|element| element.text_input_data_mut());
        let previous = input.as_ref().map(|input| input.selection_endpoints());
        let composition = self
            .ime_composition
            .as_mut()
            .filter(|ime| ime.target == target);
        match event {
            BlitzImeEvent::Enabled | BlitzImeEvent::DeleteSurrounding { .. } => {}
            BlitzImeEvent::Disabled => {
                if let Some(input) = &mut input {
                    input
                        .editor
                        .driver(&mut self.font_ctx.lock().unwrap(), &mut self.layout_ctx)
                        .clear_compose();
                }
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
                    // The text is inserted by `beforeinput`, so blurring must not insert it too.
                    ime.state = CompositionState::PendingEnd;
                    if ime.last_data != data {
                        ime.last_data = data.clone();
                        events.push(GeneratedTextInputEvent::CompositionUpdate(data.clone()));
                    }
                    BlitzInputType::InsertCompositionText
                } else {
                    BlitzInputType::InsertText
                };
                let data = Some(data);
                events.push(GeneratedTextInputEvent::BeforeInput(match &input {
                    Some(input) => input.before_input_event(input_type, data, is_composing),
                    None => BlitzBeforeInputEvent {
                        input_type,
                        data,
                        is_composing,
                    },
                }));
            }
            BlitzImeEvent::Preedit(text, cursor) => {
                if let Some(input) = &mut input {
                    let mut font_ctx = self.font_ctx.lock().unwrap();
                    let mut driver = input.editor.driver(&mut font_ctx, &mut self.layout_ctx);
                    if text.is_empty() {
                        driver.clear_compose();
                    } else {
                        driver.set_compose(&text, cursor);
                    }
                }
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
        if input.map(|input| input.selection_endpoints()) != previous {
            events.push(GeneratedTextInputEvent::SelectionChange);
        }
        events
    }
}
