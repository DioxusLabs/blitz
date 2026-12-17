use std::collections::VecDeque;

use blitz_traits::events::{DomEvent, DomEventData};

// Bound the queue in case the embedder never drains it.
const MAX_PENDING_EVENTS: usize = 1024;

/// The events queued on a document, waiting to be dispatched by an
/// [`EventDriver`](crate::EventDriver).
#[derive(Default)]
pub(crate) struct EventQueue {
    events: VecDeque<DomEvent>,
}

impl EventQueue {
    /// Queue an event.
    ///
    /// Coalesce adjacent scroll and resize notifications with the same kind, target, and source.
    pub(crate) fn push(&mut self, event: DomEvent, on_evict: impl FnOnce(&DomEvent)) {
        if matches!(
            event.data,
            DomEventData::Scroll(_) | DomEventData::Resize(_) | DomEventData::ViewportResize(_)
        ) && let Some(last) = self.events.back_mut()
            && std::mem::discriminant(&last.data) == std::mem::discriminant(&event.data)
            && last.target == event.target
            && last.source == event.source
        {
            *last = event;
            return;
        }

        if self.events.len() >= MAX_PENDING_EVENTS
            && let Some(evicted) = self.events.pop_front()
        {
            on_evict(&evicted);
        }
        self.events.push_back(event);
    }

    pub(crate) fn push_front(&mut self, event: DomEvent, on_evict: impl FnOnce(&DomEvent)) {
        if self.events.len() >= MAX_PENDING_EVENTS
            && let Some(evicted) = self.events.pop_back()
        {
            on_evict(&evicted);
        }
        self.events.push_front(event);
    }

    pub(crate) fn pop(&mut self) -> Option<DomEvent> {
        self.events.pop_front()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}
