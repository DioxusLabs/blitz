//! Deterministic text input caret blinking state machine.
//!
//! Phase progression is driven solely by the embedder-supplied [`Timestamp`] passed to
//! [`BaseDocument::resolve_frame`]. No wall-clock (`Instant::now`) reads occur inside
//! `blitz-dom`, so repeated resolves at the same timestamp are idempotent and snapshot / WPT
//! runs at [`Timestamp::ZERO`] deterministically paint a visible caret.

use std::time::Duration;

use blitz_traits::node_id::NodeId;
use blitz_traits::time::Timestamp;
use style_dom::ElementState;

use crate::{BaseDocument, events::DragMode};

/// Default half-period between caret visibility toggles (530ms, matching Windows
/// `GetCaretBlinkTime` and `parley_code_editor::DEFAULT_CARET_BLINK`).
pub const DEFAULT_CARET_BLINK_INTERVAL: Duration = Duration::from_millis(530);

/// Per-document caret blinking state.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CaretBlinkState {
    /// Half-period between visibility toggles (`None` = steady visible caret).
    pub(crate) interval: Option<Duration>,
    /// Embedder timestamp at which the current blink cycle began.
    /// `None` until the first resolve after focus gain or reset.
    pub(crate) anchor_time: Option<Timestamp>,
    /// Current caret visibility phase.
    pub(crate) visible: bool,
}

impl Default for CaretBlinkState {
    fn default() -> Self {
        Self {
            interval: Some(DEFAULT_CARET_BLINK_INTERVAL),
            anchor_time: None,
            visible: true,
        }
    }
}

impl CaretBlinkState {
    pub(crate) fn reset(&mut self) {
        self.anchor_time = None;
        self.visible = true;
    }
}

impl BaseDocument {
    /// Configure the caret blink half-period.
    ///
    /// Passing `None` or `Some(Duration::ZERO)` disables blinking so the caret remains steadily
    /// visible whenever eligible. Propagates to embedded sub-documents.
    pub fn set_caret_blink_interval(&mut self, interval: Option<Duration>) {
        let normalized = interval.filter(|d| !d.is_zero());

        for &node_id in &self.sub_document_nodes {
            if let Some(mut sub_doc) = self
                .nodes
                .get_mut(node_id)
                .and_then(|node| node.subdoc_mut())
                .map(|doc| doc.inner_mut())
            {
                sub_doc.set_caret_blink_interval(normalized);
            }
        }

        if self.caret_blink.interval != normalized {
            self.caret_blink.interval = normalized;
            self.reset_caret_blink();
            if self.has_focused_text_input() {
                self.shell_provider.request_redraw();
            }
        }
    }

    /// Whether the focused text input's caret should currently be painted.
    pub fn is_caret_visible(&self) -> bool {
        self.caret_blink_target().is_some() && self.caret_blink.visible
    }

    /// Reset the blink cycle so the caret is immediately visible and re-anchors on the next
    /// resolve pass.
    pub(crate) fn reset_caret_blink(&mut self) {
        self.caret_blink.reset();
    }

    /// Advance the caret blink phase for the current frame timestamp.
    pub(crate) fn resolve_caret_blink(&mut self, now: Timestamp) {
        let Some(node_id) = self.caret_blink_target() else {
            self.caret_blink.anchor_time = None;
            self.caret_blink.visible = true;
            return;
        };

        let interval = self.caret_blink.interval.filter(|d| !d.is_zero());
        if self.caret_blink_steady_hold(node_id) || interval.is_none() {
            self.caret_blink.anchor_time = Some(now);
            self.caret_blink.visible = true;
            return;
        }

        let Some(interval) = interval else {
            return;
        };
        let anchor = *self.caret_blink.anchor_time.get_or_insert(now);
        let elapsed = now.saturating_duration_since(anchor);
        let step = elapsed.as_nanos() / interval.as_nanos();
        self.caret_blink.visible = step.is_multiple_of(2);
    }

    /// Next timestamp at which this document's caret visibility will toggle, if blinking is
    /// currently active.
    pub(crate) fn caret_wakeup_at(&self) -> Option<Timestamp> {
        let node_id = self.caret_blink_target()?;
        if self.caret_blink_steady_hold(node_id) {
            return None;
        }

        let interval = self.caret_blink.interval.filter(|d| !d.is_zero())?;
        let Some(anchor) = self.caret_blink.anchor_time else {
            return self
                .frame_time
                .since_origin()
                .checked_add(interval)
                .map(Timestamp::from_duration);
        };

        let now = self.frame_time;
        if now < anchor {
            return anchor
                .since_origin()
                .checked_add(interval)
                .map(Timestamp::from_duration);
        }

        let interval_nanos = interval.as_nanos();
        let elapsed_nanos = now.saturating_duration_since(anchor).as_nanos();
        let wait_nanos = interval_nanos - (elapsed_nanos % interval_nanos);
        let wait = Duration::new(
            (wait_nanos / 1_000_000_000) as u64,
            (wait_nanos % 1_000_000_000) as u32,
        );
        now.since_origin()
            .checked_add(wait)
            .map(Timestamp::from_duration)
    }

    pub(crate) fn has_focused_text_input(&self) -> bool {
        self.focus_node_id.is_some_and(|node_id| {
            self.nodes
                .get(node_id)
                .and_then(|node| node.element_data())
                .is_some_and(|el| el.text_input_data().is_some())
        })
    }

    pub(crate) fn sync_window_focused(&mut self, focused: bool) {
        if self.window_focused != focused {
            self.window_focused = focused;
            if focused {
                self.reset_caret_blink();
            } else {
                self.caret_blink.anchor_time = None;
            }
        }
        for &node_id in &self.sub_document_nodes {
            if let Some(mut sub_doc) = self
                .nodes
                .get_mut(node_id)
                .and_then(|node| node.subdoc_mut())
                .map(|doc| doc.inner_mut())
            {
                sub_doc.sync_window_focused(focused);
            }
        }
    }

    fn caret_blink_target(&self) -> Option<NodeId> {
        if !self.window_focused {
            return None;
        }
        let node_id = self.focus_node_id?;
        let node = self.nodes.get(node_id)?;
        if !self.is_node_displayed(node_id) || node.element_state().contains(ElementState::DISABLED)
        {
            return None;
        }
        let input_data = node.element_data()?.text_input_data()?;
        input_data
            .editor
            .selection_is_collapsed()
            .then_some(node_id)
    }

    fn is_node_displayed(&self, node_id: NodeId) -> bool {
        let Some(node) = self.nodes.get(node_id) else {
            return false;
        };
        if !node.flags.is_in_document() {
            return false;
        }
        let mut current = Some(node_id);
        while let Some(id) = current {
            let Some(n) = self.nodes.get(id) else {
                return false;
            };
            if n.primary_styles()
                .as_ref()
                .is_some_and(|style| style.get_box().display.is_none())
            {
                return false;
            }
            current = n.parent;
        }
        true
    }

    fn caret_blink_steady_hold(&self, node_id: NodeId) -> bool {
        if matches!(self.drag_mode, DragMode::Selecting) {
            return true;
        }
        self.nodes
            .get(node_id)
            .and_then(|node| node.element_data())
            .and_then(|el| el.text_input_data())
            .is_some_and(|input_data| input_data.editor.is_composing())
    }
}
