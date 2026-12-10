//! Advancing the state of CSS animations and transitions around the style traversal, and
//! the events fired as they progress.
//!
//! <https://drafts.csswg.org/css-animations/#events>
//! <https://drafts.csswg.org/css-transitions/#transition-events>

use std::collections::HashMap;
use std::sync::atomic::Ordering;

use blitz_traits::events::{
    BlitzAnimationEvent, BlitzTransitionEvent, DomEvent, DomEventData, EventDispatchSource,
};
use blitz_traits::node_id::NodeId;
use cssparser::ToCss;
use style::animation::{
    Animation, AnimationSetKey, AnimationState, DocumentAnimationSet, KeyframesIterationState,
    Transition,
};
use style::invalidation::element::restyle_hints::RestyleHint;
use style::selector_parser::PseudoElement;

use crate::{BaseDocument, NodeTree};

/// What [`advance_animations`] hands over to [`BaseDocument::finish_animations`]
#[derive(Default)]
pub(super) struct AnimationFrame {
    /// The events of this frame, with the tree order of their animation's set among
    /// those of the same element
    events: Vec<(NodeId, u8, DomEventData)>,
    /// Those of removed elements, which have no tree order
    removed_events: Vec<(NodeId, u8, DomEventData)>,
    /// The number of animations each set has before the traversal. Stylo marks animations
    /// it updates as new, so those it adds are told apart by coming after these.
    animation_counts: HashMap<AnimationSetKey, usize>,
}

/// Run before the style traversal: mark actively animating nodes as dirty, and advance the
/// state of their animations and transitions, collecting the events for the changes.
pub(super) fn advance_animations(
    animations: &DocumentAnimationSet,
    nodes: &mut NodeTree,
    now: f64,
) -> AnimationFrame {
    let AnimationFrame {
        mut events,
        mut removed_events,
        mut animation_counts,
    } = AnimationFrame::default();
    let mut sets = animations.sets.write();
    for (key, set) in sets.iter_mut() {
        let node_id = NodeId::from_u64(key.node.id() as u64);
        let pseudo = pseudo_element_name(key);
        let order = pseudo_element_order(key);

        // Drop animations belonging to nodes that are no longer in the
        // document. A removed element is never restyled, so it would never
        // get a chance to cancel its own animations; an infinite animation
        // would then keep `has_active_animations` set forever and force a
        // redraw every frame. Emptying the set here lets the `retain` below
        // discard it so the flag can clear on this same pass.
        let in_document = nodes
            .get(node_id)
            .is_some_and(|node| node.flags.is_in_document());
        if !in_document {
            // Removing an element cancels its animations and transitions
            for animation in &set.animations {
                if !matches!(
                    animation.state,
                    AnimationState::Finished | AnimationState::Canceled
                ) {
                    let data = animation_cancel_event(animation, &pseudo, now);
                    removed_events.push((node_id, order, DomEventData::AnimationCancel(data)));
                }
            }
            for transition in &set.transitions {
                if !transition.is_new
                    && !matches!(
                        transition.state,
                        AnimationState::Finished | AnimationState::Canceled
                    )
                {
                    let data = transition_cancel_event(transition, &pseudo, now);
                    removed_events.push((node_id, order, DomEventData::TransitionCancel(data)));
                }
            }
            set.animations.clear();
            set.transitions.clear();
            continue;
        }

        // Finished `animation-fill-mode: forwards` animations stay in the set
        // but their values no longer change, so they don't need restyling.
        if set.needs_animation_ticks() {
            nodes[node_id].set_restyle_hint(RestyleHint::RESTYLE_SELF);
        }

        if !set.animations.is_empty() {
            animation_counts.insert(key.clone(), set.animations.len());
        }

        for animation in set.animations.iter_mut() {
            // Stylo doesn't use the start time of a paused animation. Keep it at what it
            // would be if the animation was running, so that it is still meaningful if
            // the animation is canceled (which loses how far through it was paused).
            if let AnimationState::Paused(progress) = animation.state {
                animation.started_at = now - progress * animation.duration;
            }

            if animation.state == AnimationState::Pending && animation.started_at <= now {
                animation.state = AnimationState::Running;
                let data = animation_start_event(animation, &pseudo);
                events.push((node_id, order, DomEventData::AnimationStart(data)));
            }

            // More than one iteration may have passed since the last frame
            let mut iterated = false;
            while animation.iterate_if_necessary(now) {
                iterated = true;
            }

            if animation.state == AnimationState::Running && animation.has_ended(now) {
                animation.state = AnimationState::Finished;
                let data = animation_end_event(animation, &pseudo);
                events.push((node_id, order, DomEventData::AnimationEnd(data)));
            } else if iterated {
                let data = animation_iteration_event(animation, &pseudo);
                events.push((node_id, order, DomEventData::AnimationIteration(data)));
            }
        }

        for transition in set.transitions.iter_mut() {
            if transition.state == AnimationState::Pending && transition.start_time <= now {
                transition.state = AnimationState::Running;
                let data = transition_start_event(transition, &pseudo);
                events.push((node_id, order, DomEventData::TransitionStart(data)));
            }
            if transition.state == AnimationState::Running && transition.has_ended(now) {
                transition.state = AnimationState::Finished;
                let data = transition_end_event(transition, &pseudo);
                events.push((node_id, order, DomEventData::TransitionEnd(data)));
            }
        }
    }
    drop(sets);

    AnimationFrame {
        events,
        removed_events,
        animation_counts,
    }
}

impl BaseDocument {
    /// Run after the style traversal: collect the events for the animations and
    /// transitions which the traversal canceled or created (those created with no delay
    /// start in this same frame), drop the sets which are done with, and return the
    /// frame's events in the order they are to be dispatched in.
    pub(super) fn finish_animations(&self, now: f64, frame: AnimationFrame) -> Vec<DomEvent> {
        let AnimationFrame {
            mut events,
            removed_events,
            animation_counts,
        } = frame;
        let mut sets = self.animations.sets.write();
        for (key, set) in sets.iter_mut() {
            let node_id = NodeId::from_u64(key.node.id() as u64);
            let pseudo = pseudo_element_name(key);
            let order = pseudo_element_order(key);

            let old_animation_count = animation_counts.get(key).copied().unwrap_or(0);
            for (idx, animation) in set.animations.iter_mut().enumerate() {
                match animation.state {
                    AnimationState::Canceled => {
                        if !animation_had_finished(animation, now) {
                            let data = animation_cancel_event(animation, &pseudo, now);
                            events.push((node_id, order, DomEventData::AnimationCancel(data)));
                        }
                    }
                    AnimationState::Pending if animation.is_new && animation.started_at <= now => {
                        animation.state = AnimationState::Running;
                        let data = animation_start_event(animation, &pseudo);
                        events.push((node_id, order, DomEventData::AnimationStart(data)));
                    }
                    // An animation which is created paused never becomes pending, and one
                    // unpaused after its delay goes straight to running
                    AnimationState::Paused(progress)
                        if idx >= old_animation_count && progress >= 0.0 =>
                    {
                        let data = animation_start_event(animation, &pseudo);
                        events.push((node_id, order, DomEventData::AnimationStart(data)));
                    }
                    _ => {}
                }
                animation.is_new = false;
            }

            for transition in set.transitions.iter_mut() {
                if transition.state == AnimationState::Canceled {
                    if !transition.is_new && !transition.has_ended(now) {
                        let data = transition_cancel_event(transition, &pseudo, now);
                        events.push((node_id, order, DomEventData::TransitionCancel(data)));
                    }
                } else if transition.is_new {
                    let data = transition_run_event(transition, &pseudo);
                    events.push((node_id, order, DomEventData::TransitionRun(data)));
                    if transition.state == AnimationState::Pending && transition.start_time <= now {
                        transition.state = AnimationState::Running;
                        let data = transition_start_event(transition, &pseudo);
                        events.push((node_id, order, DomEventData::TransitionStart(data)));
                    }
                }
                transition.is_new = false;
            }

            set.clear_canceled_animations();
        }
        let mut finished = Vec::new();
        sets.retain(|key, state| {
            let keep = !state.is_empty();
            if !keep {
                finished.push(key.node);
            }
            keep
        });
        // Clear `may_have_animations` on elements whose last set (including
        // their pseudo-elements' sets) was just removed.
        for node in finished {
            if sets.keys().any(|key| key.node == node) {
                continue;
            }
            let node_id = NodeId::from_u64(node.id() as u64);
            if let Some(data) = self.nodes.get(node_id).and_then(|node| node.element_data()) {
                data.may_have_animations.store(false, Ordering::Relaxed);
            }
        }
        drop(sets);

        // Events are dispatched in the tree order of their targets, with those of an element
        // before those of its pseudo-elements. The sort keeps each animation's own events in
        // the order they happened.
        if events.len() > 1 {
            events.sort_by(|(node_a, order_a, _), (node_b, order_b, _)| {
                self.compare_document_order(*node_a, *node_b)
                    .then(order_a.cmp(order_b))
            });
        }

        let timestamp = self.frame_time();
        let source = EventDispatchSource::UserAgent;
        removed_events
            .into_iter()
            .chain(events)
            .map(|(node_id, _, data)| DomEvent::new(node_id, data, source, timestamp))
            .collect()
    }
}

/// The value of the `pseudoElement` attribute of the events of the animations in a set
fn pseudo_element_name(key: &AnimationSetKey) -> String {
    key.pseudo_element
        .as_ref()
        .map(|pseudo| pseudo.to_css_string())
        .unwrap_or_default()
}

/// Where the events of the animations in a set sort among those of the same element's other
/// sets: the element itself, then `::marker`, `::before` and `::after`
fn pseudo_element_order(key: &AnimationSetKey) -> u8 {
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
fn animation_had_finished(animation: &Animation, now: f64) -> bool {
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
fn animation_start_event(animation: &Animation, pseudo_element: &str) -> BlitzAnimationEvent {
    // An animation with a negative delay starts part way through
    let elapsed = (-animation.delay).clamp(0.0, active_duration(animation));
    animation_event(animation, pseudo_element, elapsed)
}

/// The data of the `animationiteration` event of an animation which has just begun a new
/// iteration
fn animation_iteration_event(animation: &Animation, pseudo_element: &str) -> BlitzAnimationEvent {
    let elapsed = completed_iterations(animation) * animation.duration;
    animation_event(animation, pseudo_element, elapsed)
}

/// The data of the `animationend` event of an animation
fn animation_end_event(animation: &Animation, pseudo_element: &str) -> BlitzAnimationEvent {
    animation_event(animation, pseudo_element, active_duration(animation))
}

/// The data of the `animationcancel` event of an animation canceled at `now`
fn animation_cancel_event(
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
fn transition_run_event(transition: &Transition, pseudo_element: &str) -> BlitzTransitionEvent {
    transition_event(transition, pseudo_element, 0.0)
}

/// The data of the `transitionstart` event of a transition
fn transition_start_event(transition: &Transition, pseudo_element: &str) -> BlitzTransitionEvent {
    // A transition with a negative delay starts part way through
    let elapsed = (-transition.delay).clamp(0.0, transition.property_animation.duration);
    transition_event(transition, pseudo_element, elapsed)
}

/// The data of the `transitionend` event of a transition
fn transition_end_event(transition: &Transition, pseudo_element: &str) -> BlitzTransitionEvent {
    transition_event(
        transition,
        pseudo_element,
        transition.property_animation.duration,
    )
}

/// The data of the `transitioncancel` event of a transition canceled at `now`
fn transition_cancel_event(
    transition: &Transition,
    pseudo_element: &str,
    now: f64,
) -> BlitzTransitionEvent {
    // `start_time` is in the future for a transition which is still in its delay
    let elapsed = (now - transition.start_time).clamp(0.0, transition.property_animation.duration);
    transition_event(transition, pseudo_element, elapsed)
}
