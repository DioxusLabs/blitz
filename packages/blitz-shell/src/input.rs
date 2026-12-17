use atomic_refcell::AtomicRefCell;
use blitz_traits::events::{
    BlitzPointerEvent, BlitzPointerId, KeyState, MouseEventButton, MouseEventButtons,
    PointerCoords, PointerDetails, UiEventData,
};
use keyboard_types::Modifiers;
use std::sync::Arc;

/// Input state for a view, independent of the window system.
#[derive(Default)]
pub struct ViewInputState {
    modifiers: Modifiers,
    buttons: MouseEventButtons,
    /// Last pointer position in physical pixels.
    pointer_pos: (f64, f64),
    /// Pressed non-mouse pointers, in press order. Dispatched events share this
    /// list, but entries in it have empty lists themselves to avoid cycles.
    active_events: Arc<AtomicRefCell<Vec<BlitzPointerEvent>>>,
}

impl ViewInputState {
    pub fn modifiers(&self) -> Modifiers {
        self.modifiers
    }

    pub fn set_modifiers(&mut self, modifiers: Modifiers) {
        self.modifiers = modifiers;
    }

    pub fn buttons(&self) -> MouseEventButtons {
        self.buttons
    }

    /// Last pointer position in physical pixels.
    pub fn pointer_pos(&self) -> (f64, f64) {
        self.pointer_pos
    }

    pub fn pointer_move(
        &mut self,
        id: BlitzPointerId,
        primary: bool,
        position: (f64, f64),
        coords: PointerCoords,
        details: PointerDetails,
    ) -> UiEventData {
        self.pointer_pos = position;
        let event = self.pointer_event(id, primary, coords, MouseEventButton::default(), details);
        if !id.is_mouse()
            && let Some(active) = self
                .active_events
                .borrow_mut()
                .iter_mut()
                .find(|e| e.id == id)
        {
            *active = Self::stored_pointer(&event);
        }
        UiEventData::PointerMove(event)
    }

    /// Dispatch pointer events synchronously so the active-pointer list reflects
    /// the right state for each event, including the synthetic move.
    pub fn pointer_button(
        &mut self,
        id: BlitzPointerId,
        primary: bool,
        (position, coords): ((f64, f64), PointerCoords),
        button: MouseEventButton,
        state: KeyState,
        mut dispatch: impl FnMut(UiEventData),
    ) {
        self.pointer_pos = position;
        match state {
            KeyState::Pressed => self.buttons |= button.into(),
            KeyState::Released => self.buttons ^= button.into(),
        }

        // TODO: details for pointer up/down events
        let event = self.pointer_event(id, primary, coords, button, PointerDetails::default());
        if !id.is_mouse() {
            if state.is_pressed() {
                let mut active = self.active_events.borrow_mut();
                let stored = Self::stored_pointer(&event);
                if let Some(existing) = active.iter_mut().find(|e| e.id == id) {
                    *existing = stored;
                } else {
                    active.push(stored);
                }
            }

            // Touch button input needs a move to update the hover/hit position.
            let moved = BlitzPointerEvent {
                button: MouseEventButton::default(),
                ..event.clone()
            };
            dispatch(UiEventData::PointerMove(moved));

            if !state.is_pressed() {
                self.remove_active_pointer(id);
            }
        }

        dispatch(match state {
            KeyState::Pressed => UiEventData::PointerDown(event),
            KeyState::Released => UiEventData::PointerUp(event),
        });
    }

    /// A non-mouse pointer that leaves without being released was cancelled.
    /// Call this before emitting the leave event.
    pub fn cancel_pointer_on_leave(
        &mut self,
        id: BlitzPointerId,
        primary: bool,
        position: (f64, f64),
        coords: PointerCoords,
    ) -> Option<UiEventData> {
        if id.is_mouse() || !self.remove_active_pointer(id) {
            return None;
        }
        self.pointer_pos = position;
        self.buttons ^= MouseEventButton::Main.into();
        Some(UiEventData::PointerCancel(self.pointer_event(
            id,
            primary,
            coords,
            MouseEventButton::Main,
            PointerDetails::default(),
        )))
    }

    pub fn pointer_leave(
        &self,
        id: BlitzPointerId,
        primary: bool,
        coords: PointerCoords,
    ) -> UiEventData {
        UiEventData::PointerLeave(self.pointer_event(
            id,
            primary,
            coords,
            MouseEventButton::default(),
            PointerDetails::default(),
        ))
    }

    fn pointer_event(
        &self,
        id: BlitzPointerId,
        primary: bool,
        coords: PointerCoords,
        button: MouseEventButton,
        details: PointerDetails,
    ) -> BlitzPointerEvent {
        BlitzPointerEvent {
            id,
            is_primary: primary,
            coords,
            button,
            buttons: self.buttons,
            mods: self.modifiers,
            details,
            element: Default::default(),
            active_pointers: Arc::clone(&self.active_events),
        }
    }

    fn stored_pointer(event: &BlitzPointerEvent) -> BlitzPointerEvent {
        BlitzPointerEvent {
            active_pointers: Default::default(),
            ..event.clone()
        }
    }

    fn remove_active_pointer(&self, id: BlitzPointerId) -> bool {
        let mut active = self.active_events.borrow_mut();
        let len_before = active.len();
        active.retain(|e| e.id != id);
        active.len() != len_before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coords(x: f32) -> PointerCoords {
        PointerCoords {
            page_x: x,
            page_y: 0.0,
            screen_x: x,
            screen_y: 0.0,
            client_x: x,
            client_y: 0.0,
        }
    }

    #[test]
    fn tracks_mouse_buttons_and_modifiers() {
        let mut input = ViewInputState::default();
        assert!(input.modifiers().is_empty());
        input.set_modifiers(Modifiers::CONTROL);
        assert_eq!(input.modifiers(), Modifiers::CONTROL);
        assert!(input.buttons().is_empty());
        for (button, state, expected) in [
            (
                MouseEventButton::Main,
                KeyState::Pressed,
                MouseEventButtons::Primary,
            ),
            (
                MouseEventButton::Secondary,
                KeyState::Pressed,
                MouseEventButtons::Primary | MouseEventButtons::Secondary,
            ),
            (
                MouseEventButton::Main,
                KeyState::Released,
                MouseEventButtons::Secondary,
            ),
            (
                MouseEventButton::Secondary,
                KeyState::Released,
                MouseEventButtons::None,
            ),
        ] {
            let mut dispatched = 0;
            input.pointer_button(
                BlitzPointerId::MOUSE,
                true,
                ((2.0, 0.0), coords(1.0)),
                button,
                state,
                |event| {
                    dispatched += 1;
                    let event = match (state, event) {
                        (KeyState::Pressed, UiEventData::PointerDown(event))
                        | (KeyState::Released, UiEventData::PointerUp(event)) => event,
                        _ => panic!("unexpected mouse button event"),
                    };
                    assert_eq!(event.button, button);
                    assert_eq!(event.buttons, expected);
                    assert_eq!(event.mods, Modifiers::CONTROL);
                    assert!(event.active_pointers.borrow().is_empty());
                },
            );
            assert_eq!(dispatched, 1);
            assert_eq!(input.buttons(), expected);
        }
        assert_eq!(input.pointer_pos(), (2.0, 0.0));
    }

    #[test]
    fn dispatches_touch_moves_before_button_events() {
        let mut input = ViewInputState::default();
        let id = BlitzPointerId::finger(0);
        let mut seen = Vec::new();
        let mut dispatch = |event| {
            let (kind, event) = match event {
                UiEventData::PointerMove(event) => ("move", event),
                UiEventData::PointerDown(event) => ("down", event),
                UiEventData::PointerUp(event) => ("up", event),
                _ => panic!("unexpected touch button event"),
            };
            let active = event.active_pointers.borrow();
            seen.push((
                kind,
                active.first().map(|event| (event.id, event.coords.page_x)),
            ));
            assert!(
                active
                    .iter()
                    .all(|event| event.active_pointers.borrow().is_empty())
            );
        };

        input.pointer_button(
            id,
            true,
            ((2.0, 0.0), coords(1.0)),
            MouseEventButton::Main,
            KeyState::Pressed,
            &mut dispatch,
        );
        let event =
            input.pointer_move(id, true, (8.0, 0.0), coords(4.0), PointerDetails::default());
        assert!(matches!(event, UiEventData::PointerMove(_)));
        assert_eq!(input.pointer_pos(), (8.0, 0.0));
        input.pointer_button(
            id,
            true,
            ((10.0, 0.0), coords(5.0)),
            MouseEventButton::Main,
            KeyState::Released,
            dispatch,
        );

        assert_eq!(
            seen,
            [
                ("move", Some((id, 1.0))),
                ("down", Some((id, 1.0))),
                ("move", Some((id, 4.0))),
                ("up", None),
            ]
        );
        assert!(input.active_events.borrow().is_empty());
    }

    #[test]
    fn cancels_only_active_non_mouse_pointers_on_leave() {
        let mut input = ViewInputState::default();
        let id = BlitzPointerId::finger(0);
        assert!(
            input
                .cancel_pointer_on_leave(id, true, (2.0, 0.0), coords(1.0))
                .is_none()
        );
        assert_eq!(input.pointer_pos(), (0.0, 0.0));

        input.pointer_button(
            id,
            true,
            ((2.0, 0.0), coords(1.0)),
            MouseEventButton::Main,
            KeyState::Pressed,
            |_| {},
        );
        assert!(
            input
                .cancel_pointer_on_leave(BlitzPointerId::MOUSE, true, (4.0, 0.0), coords(2.0))
                .is_none()
        );
        assert_eq!(input.buttons(), MouseEventButtons::Primary);

        let Some(UiEventData::PointerCancel(event)) =
            input.cancel_pointer_on_leave(id, true, (6.0, 0.0), coords(3.0))
        else {
            panic!("expected cancellation for an active touch");
        };
        assert_eq!(event.id, id);
        assert!(event.active_pointers.borrow().is_empty());
        assert!(event.buttons.is_empty());
        assert_eq!(input.pointer_pos(), (6.0, 0.0));
        assert!(
            matches!(input.pointer_leave(id, true, coords(3.0)), UiEventData::PointerLeave(event) if event.id == id && event.buttons.is_empty())
        );
        assert!(
            input
                .cancel_pointer_on_leave(id, true, (8.0, 0.0), coords(4.0))
                .is_none()
        );
    }
}
