//! Integration with blitz-dom's event driver

use blitz_dom::{Document, EventHandler, NodeId};
use blitz_traits::events::{DomEvent, EventState};

use crate::runtime::ScriptRuntime;

/// An [`EventHandler`] which dispatches DOM events to JavaScript event listeners
/// before Blitz's default actions run.
pub(crate) struct ScriptEventHandler<'rt> {
    pub runtime: &'rt mut ScriptRuntime,
}

impl EventHandler for ScriptEventHandler<'_> {
    fn handle_event(
        &mut self,
        chain: &[NodeId],
        event: &mut DomEvent,
        _doc: &mut dyn Document,
        event_state: &mut EventState,
    ) {
        // Listeners (and the timers they schedule) run at the time of the event
        let ctx = &self.runtime.ctx;
        let elapsed = event.timestamp - ctx.doc.borrow().time_origin();
        ctx.state.borrow().clock.advance_to(elapsed);
        self.runtime.dispatch_dom_event(chain, event, event_state);
    }
}
