//! The data of the events fired by CSS animations and transitions as they progress.
//!
//! <https://drafts.csswg.org/css-animations/#events>
//! <https://drafts.csswg.org/css-transitions/#transition-events>

use blitz_traits::events::{BlitzAnimationEvent, BlitzTransitionEvent};
use cssparser::ToCss;
use style::animation::{Animation, AnimationSetKey, KeyframesIterationState, Transition};
use style::selector_parser::PseudoElement;

/// The value of the `pseudoElement` attribute of the events of the animations in a set
pub(super) fn pseudo_element_name(key: &AnimationSetKey) -> String {
    key.pseudo_element
        .as_ref()
        .map(|pseudo| pseudo.to_css_string())
        .unwrap_or_default()
}

/// Where the events of the animations in a set sort among those of the same element's other
/// sets: the element itself, then `::marker`, `::before` and `::after`
pub(super) fn pseudo_element_order(key: &AnimationSetKey) -> u8 {
    match key.pseudo_element {
        None => 0,
        Some(PseudoElement::Marker) => 1,
        Some(PseudoElement::Before) => 2,
        Some(PseudoElement::After) => 3,
        Some(_) => 4,
    }
}

/// The number of iterations an animation has completed
fn completed_iterations(animation: &Animation) -> f64 {
    match animation.iteration_state {
        KeyframesIterationState::Finite(current, _) => current,
        KeyframesIterationState::Infinite(current) => current,
    }
}

/// The total time an animation runs for, excluding its delay
fn active_duration(animation: &Animation) -> f64 {
    match animation.iteration_state {
        KeyframesIterationState::Finite(_, max) => max * animation.duration,
        KeyframesIterationState::Infinite(_) => f64::INFINITY,
    }
}

/// Whether an animation had already finished at `now`, whatever its current state.
///
/// Used for canceled animations, whose state no longer says whether they were still
/// running when they were canceled.
pub(super) fn animation_had_finished(animation: &Animation, now: f64) -> bool {
    match animation.iteration_state {
        KeyframesIterationState::Finite(current, max) => {
            let remaining = max - current;
            remaining <= 1.0 && (now - animation.started_at) / animation.duration >= remaining
        }
        KeyframesIterationState::Infinite(_) => false,
    }
}

fn animation_event(
    animation: &Animation,
    pseudo_element: &str,
    elapsed: f64,
) -> BlitzAnimationEvent {
    BlitzAnimationEvent {
        animation_name: animation.name.to_string(),
        elapsed_time: elapsed as f32,
        pseudo_element: pseudo_element.to_string(),
    }
}

/// The data of the `animationstart` event of an animation
pub(super) fn animation_start_event(
    animation: &Animation,
    pseudo_element: &str,
) -> BlitzAnimationEvent {
    // An animation with a negative delay starts part way through
    let elapsed = (-animation.delay).clamp(0.0, active_duration(animation));
    animation_event(animation, pseudo_element, elapsed)
}

/// The data of the `animationiteration` event of an animation which has just begun a new
/// iteration
pub(super) fn animation_iteration_event(
    animation: &Animation,
    pseudo_element: &str,
) -> BlitzAnimationEvent {
    let elapsed = completed_iterations(animation) * animation.duration;
    animation_event(animation, pseudo_element, elapsed)
}

/// The data of the `animationend` event of an animation
pub(super) fn animation_end_event(
    animation: &Animation,
    pseudo_element: &str,
) -> BlitzAnimationEvent {
    animation_event(animation, pseudo_element, active_duration(animation))
}

/// The data of the `animationcancel` event of an animation canceled at `now`
pub(super) fn animation_cancel_event(
    animation: &Animation,
    pseudo_element: &str,
    now: f64,
) -> BlitzAnimationEvent {
    // `started_at` is the start of the current iteration, and is in the future for an
    // animation which is still in its delay
    let elapsed =
        completed_iterations(animation) * animation.duration + (now - animation.started_at);
    let elapsed = elapsed.clamp(0.0, active_duration(animation));
    animation_event(animation, pseudo_element, elapsed)
}

fn transition_event(
    transition: &Transition,
    pseudo_element: &str,
    elapsed: f64,
) -> BlitzTransitionEvent {
    BlitzTransitionEvent {
        property_name: transition
            .property_animation
            .property_id()
            .name()
            .into_owned(),
        elapsed_time: elapsed as f32,
        pseudo_element: pseudo_element.to_string(),
    }
}

/// The data of the `transitionrun` event of a transition
pub(super) fn transition_run_event(
    transition: &Transition,
    pseudo_element: &str,
) -> BlitzTransitionEvent {
    transition_event(transition, pseudo_element, 0.0)
}

/// The data of the `transitionstart` event of a transition
pub(super) fn transition_start_event(
    transition: &Transition,
    pseudo_element: &str,
) -> BlitzTransitionEvent {
    // A transition with a negative delay starts part way through
    let elapsed = (-transition.delay).clamp(0.0, transition.property_animation.duration);
    transition_event(transition, pseudo_element, elapsed)
}

/// The data of the `transitionend` event of a transition
pub(super) fn transition_end_event(
    transition: &Transition,
    pseudo_element: &str,
) -> BlitzTransitionEvent {
    transition_event(
        transition,
        pseudo_element,
        transition.property_animation.duration,
    )
}

/// The data of the `transitioncancel` event of a transition canceled at `now`
pub(super) fn transition_cancel_event(
    transition: &Transition,
    pseudo_element: &str,
    now: f64,
) -> BlitzTransitionEvent {
    // `start_time` is in the future for a transition which is still in its delay
    let elapsed = (now - transition.start_time).clamp(0.0, transition.property_animation.duration);
    transition_event(transition, pseudo_element, elapsed)
}
