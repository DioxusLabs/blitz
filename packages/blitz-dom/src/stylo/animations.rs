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
use blitz_traits::time::Timestamp;
use cssparser::ToCss;
use style::animation::{
    Animation, AnimationSetKey, AnimationState, DocumentAnimationSet, ElementAnimationSet,
    KeyframesIterationState, Transition,
};
use style::invalidation::element::restyle_hints::RestyleHint;

use crate::{BaseDocument, NodeTree};

/// Runs a frame of a document's CSS animations and transitions, in two steps either side of
/// the style traversal: [`advance`](Self::advance), then [`finish`](Self::finish).
pub(super) struct AnimationDriver {
    /// The time of the frame on the animation timeline, in seconds
    now: f64,
    /// The time of the frame, for its events
    timestamp: Timestamp,
    /// The events of this frame so far
    events: Vec<DomEvent>,
    /// The number of animations each set has before the traversal. Stylo marks animations
    /// it updates as new, so those it adds are told apart by coming after these.
    animation_counts: HashMap<AnimationSetKey, usize>,
}

impl AnimationDriver {
    pub(super) fn new(now: f64, timestamp: Timestamp) -> Self {
        Self {
            now,
            timestamp,
            events: Vec::new(),
            animation_counts: HashMap::new(),
        }
    }

    /// Run before the style traversal: mark actively animating nodes as dirty, and advance the
    /// state of their animations and transitions, collecting the events for the changes.
    pub(super) fn advance(&mut self, animations: &DocumentAnimationSet, nodes: &mut NodeTree) {
        let Self {
            now,
            timestamp,
            events,
            animation_counts,
        } = self;
        let (now, timestamp) = (*now, *timestamp);
        let mut sets = animations.sets.write();
        for (key, set) in sets.iter_mut() {
            let node_id = NodeId::from_u64(key.node.id() as u64);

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
                let animation_count = set.animations.len();
                SetEvents::new(key, timestamp, events).cancel_all(set, animation_count, now);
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

            let mut set_events = SetEvents::new(key, timestamp, events);

            for animation in set.animations.iter_mut() {
                // Stylo doesn't use the start time of a paused animation. Keep it at what it
                // would be if the animation was running, so that it is still meaningful if
                // the animation is canceled (which loses how far through it was paused).
                if let AnimationState::Paused(progress) = animation.state {
                    animation.started_at = now - progress * animation.duration;
                }

                if animation.state == AnimationState::Pending && animation.started_at <= now {
                    animation.state = AnimationState::Running;
                    set_events.animation_start(animation);
                }

                // More than one iteration may have passed since the last frame
                let mut iterated = false;
                while animation.iterate_if_necessary(now) {
                    iterated = true;
                }

                if animation.state == AnimationState::Running && animation.has_ended(now) {
                    animation.state = AnimationState::Finished;
                    set_events.animation_end(animation);
                } else if iterated {
                    set_events.animation_iteration(animation);
                }
            }

            for transition in set.transitions.iter_mut() {
                if transition.state == AnimationState::Pending && transition.start_time <= now {
                    transition.state = AnimationState::Running;
                    set_events.transition_start(transition);
                }
                if transition.state == AnimationState::Running && transition.has_ended(now) {
                    transition.state = AnimationState::Finished;
                    set_events.transition_end(transition);
                }
            }
        }
    }

    /// Run after the style traversal: collect the events for the animations and
    /// transitions which the traversal canceled or created (those created with no delay
    /// start in this same frame), drop the sets which are done with, and return the
    /// frame's events in the order they are to be dispatched in.
    pub(super) fn finish(self, document: &BaseDocument) -> Vec<DomEvent> {
        let Self {
            now,
            timestamp,
            mut events,
            animation_counts,
        } = self;
        let mut sets = document.animations.sets.write();
        for (key, set) in sets.iter_mut() {
            let mut set_events = SetEvents::new(key, timestamp, &mut events);
            let old_animation_count = animation_counts.get(key).copied().unwrap_or(0);

            // Drop the animations and transitions of elements which the traversal has just
            // made `display: none`, or put in a `display: none` subtree (whose styles Stylo
            // clears). Stylo never cancels these itself, so an infinite animation would keep
            // `has_active_animations` set forever. Doing it here rather than in `advance`
            // cancels them in the same frame as the change.
            if !is_rendered(document, key) {
                set_events.cancel_all(set, old_animation_count, now);
                set.animations.clear();
                set.transitions.clear();
                continue;
            }

            for (idx, animation) in set.animations.iter_mut().enumerate() {
                match animation.state {
                    AnimationState::Canceled => {
                        if !animation_had_finished(animation, now) {
                            set_events.animation_cancel(animation, now);
                        }
                    }
                    AnimationState::Pending if animation.is_new && animation.started_at <= now => {
                        animation.state = AnimationState::Running;
                        set_events.animation_start(animation);
                    }
                    // An animation which is created paused never becomes pending, and one
                    // unpaused after its delay goes straight to running
                    AnimationState::Paused(progress)
                        if idx >= old_animation_count && progress >= 0.0 =>
                    {
                        set_events.animation_start(animation);
                    }
                    _ => {}
                }
                animation.is_new = false;
            }

            for transition in set.transitions.iter_mut() {
                if transition.state == AnimationState::Canceled {
                    if !transition.is_new && !transition.has_ended(now) {
                        set_events.transition_cancel(transition, now);
                    }
                } else if transition.is_new {
                    set_events.transition_run(transition);
                    if transition.state == AnimationState::Pending && transition.start_time <= now {
                        transition.state = AnimationState::Running;
                        set_events.transition_start(transition);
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
            if let Some(data) = document
                .nodes
                .get(node_id)
                .and_then(|node| node.element_data())
            {
                data.may_have_animations.store(false, Ordering::Relaxed);
            }
        }
        drop(sets);

        // Events are dispatched in the tree order of their targets, with those of an element
        // before those of its pseudo-elements. Those of removed elements have no tree order,
        // and go last. The sort keeps each animation's own events in the order they happened.
        if events.len() > 1 {
            let mut targets: Vec<NodeId> = events.iter().map(|event| event.target).collect();
            targets.sort_unstable();
            targets.dedup();
            targets.retain(|&node_id| {
                let node = document.nodes.get(node_id);
                node.is_some_and(|node| node.flags.is_in_document())
            });
            targets.sort_by_cached_key(|&node_id| document.tree_path(node_id));
            let tree_order: HashMap<NodeId, usize> = targets.into_iter().zip(0..).collect();
            events.sort_by_key(|event| {
                let tree_order = tree_order.get(&event.target).copied();
                (
                    tree_order.unwrap_or(usize::MAX),
                    pseudo_element_order(&event.data),
                )
            });
        }

        events
    }
}

/// Whether the element of an animation set is in the document and generates a box: it has
/// styles (those in a `display: none` subtree don't), and they aren't `display: none`
fn is_rendered(document: &BaseDocument, key: &AnimationSetKey) -> bool {
    let node_id = NodeId::from_u64(key.node.id() as u64);
    document.nodes.get(node_id).is_some_and(|node| {
        node.flags.is_in_document()
            && node
                .primary_styles()
                .is_some_and(|style| !style.get_box().display.is_none())
    })
}

/// Where an event sorts among those of the same element: those of the element itself, then
/// those of its `::marker`, `::before` and `::after`
fn pseudo_element_order(data: &DomEventData) -> u8 {
    let pseudo_element = match data {
        DomEventData::AnimationStart(event)
        | DomEventData::AnimationIteration(event)
        | DomEventData::AnimationEnd(event)
        | DomEventData::AnimationCancel(event) => &event.pseudo_element,
        DomEventData::TransitionRun(event)
        | DomEventData::TransitionStart(event)
        | DomEventData::TransitionEnd(event)
        | DomEventData::TransitionCancel(event) => &event.pseudo_element,
        _ => return 0,
    };
    match pseudo_element.as_str() {
        "" => 0,
        "::marker" => 1,
        "::before" => 2,
        "::after" => 3,
        _ => 4,
    }
}

/// Collects the events of the animations and transitions in one set
struct SetEvents<'a> {
    /// The element the events are dispatched to: the originating element for a
    /// pseudo-element's set
    node_id: NodeId,
    /// The value of the events' `pseudoElement` attribute
    pseudo_element: String,
    timestamp: Timestamp,
    events: &'a mut Vec<DomEvent>,
}

impl<'a> SetEvents<'a> {
    fn new(key: &AnimationSetKey, timestamp: Timestamp, events: &'a mut Vec<DomEvent>) -> Self {
        let pseudo_element = key
            .pseudo_element
            .as_ref()
            .map(|pseudo| pseudo.to_css_string())
            .unwrap_or_default();
        Self {
            node_id: NodeId::from_u64(key.node.id() as u64),
            pseudo_element,
            timestamp,
            events,
        }
    }

    fn push(&mut self, data: DomEventData) {
        let source = EventDispatchSource::UserAgent;
        self.events
            .push(DomEvent::new(self.node_id, data, source, self.timestamp));
    }

    fn animation_event(&self, animation: &Animation, elapsed: f64) -> BlitzAnimationEvent {
        BlitzAnimationEvent {
            animation_name: animation.name.to_string(),
            elapsed_time: elapsed as f32,
            pseudo_element: self.pseudo_element.clone(),
        }
    }

    fn animation_start(&mut self, animation: &Animation) {
        // An animation with a negative delay starts part way through
        let elapsed = (-animation.delay).clamp(0.0, active_duration(animation));
        let data = self.animation_event(animation, elapsed);
        self.push(DomEventData::AnimationStart(data));
    }

    /// For an animation which has just begun a new iteration
    fn animation_iteration(&mut self, animation: &Animation) {
        let elapsed = completed_iterations(animation) * animation.duration;
        let data = self.animation_event(animation, elapsed);
        self.push(DomEventData::AnimationIteration(data));
    }

    fn animation_end(&mut self, animation: &Animation) {
        let data = self.animation_event(animation, active_duration(animation));
        self.push(DomEventData::AnimationEnd(data));
    }

    /// For the animations and transitions of a set which is about to be emptied at `now`:
    /// those which have run and not yet finished are canceled. Those created by this
    /// frame's traversal (the animations after the first `old_animation_count`) have fired
    /// no events, so they are dropped silently.
    fn cancel_all(&mut self, set: &ElementAnimationSet, old_animation_count: usize, now: f64) {
        for animation in &set.animations[..old_animation_count.min(set.animations.len())] {
            let canceled = match animation.state {
                AnimationState::Finished => false,
                AnimationState::Canceled => !animation_had_finished(animation, now),
                _ => true,
            };
            if canceled {
                self.animation_cancel(animation, now);
            }
        }
        for transition in &set.transitions {
            let canceled = match transition.state {
                _ if transition.is_new => false,
                AnimationState::Finished => false,
                AnimationState::Canceled => !transition.has_ended(now),
                _ => true,
            };
            if canceled {
                self.transition_cancel(transition, now);
            }
        }
    }

    /// For an animation canceled at `now`
    fn animation_cancel(&mut self, animation: &Animation, now: f64) {
        // `started_at` is the start of the current iteration, and is in the future for an
        // animation which is still in its delay
        let elapsed =
            completed_iterations(animation) * animation.duration + (now - animation.started_at);
        let elapsed = elapsed.clamp(0.0, active_duration(animation));
        let data = self.animation_event(animation, elapsed);
        self.push(DomEventData::AnimationCancel(data));
    }

    fn transition_event(&self, transition: &Transition, elapsed: f64) -> BlitzTransitionEvent {
        let property = transition.property_animation.property_id();
        BlitzTransitionEvent {
            property_name: property.name().into_owned(),
            elapsed_time: elapsed as f32,
            pseudo_element: self.pseudo_element.clone(),
        }
    }

    fn transition_run(&mut self, transition: &Transition) {
        let data = self.transition_event(transition, 0.0);
        self.push(DomEventData::TransitionRun(data));
    }

    fn transition_start(&mut self, transition: &Transition) {
        // A transition with a negative delay starts part way through
        let duration = transition.property_animation.duration;
        let data = self.transition_event(transition, (-transition.delay).clamp(0.0, duration));
        self.push(DomEventData::TransitionStart(data));
    }

    fn transition_end(&mut self, transition: &Transition) {
        let data = self.transition_event(transition, transition.property_animation.duration);
        self.push(DomEventData::TransitionEnd(data));
    }

    /// For a transition canceled at `now`
    fn transition_cancel(&mut self, transition: &Transition, now: f64) {
        // `start_time` is in the future for a transition which is still in its delay
        let duration = transition.property_animation.duration;
        let elapsed = (now - transition.start_time).clamp(0.0, duration);
        let data = self.transition_event(transition, elapsed);
        self.push(DomEventData::TransitionCancel(data));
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
