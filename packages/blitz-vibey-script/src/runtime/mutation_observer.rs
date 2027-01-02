//! `MutationObserver`: records of the changes that script makes to the tree.
//!
//! The native functions that change the tree report what they did here. Changes that Blitz
//! makes by itself (such as opening `<details>` on a click) are not recorded, and neither are
//! changes in a subtree after it was removed from the observed one.

use blitz_dom::{BaseDocument, DocumentMutator, NodeId};
use boa_engine::job::PromiseJob;
use boa_engine::object::JsObject;
use boa_engine::object::builtins::JsArray;
use boa_engine::{Context, JsNativeError, JsResult, JsString, JsValue, js_string};

use super::events::report_js_error;
use crate::dom::{define_value, dom_ctx, js_str, node_or_null, this_node_id, to_rust_string};
use crate::state::DomCtx;

/// What an observer wants to know about a node
struct Options {
    child_list: bool,
    attributes: bool,
    character_data: bool,
    subtree: bool,
    attribute_old_value: bool,
    character_data_old_value: bool,
    attribute_filter: Option<Vec<String>>,
}

struct Observer {
    object: JsObject,
    callback: JsObject,
    nodes: Vec<(NodeId, Options)>,
    records: Vec<Record>,
}

/// The observers that observe something
#[derive(Default)]
pub(crate) struct MutationObservers {
    observers: Vec<Observer>,
    /// Whether the job that calls the observers is queued
    is_scheduled: bool,
}

#[derive(Clone)]
enum Change {
    ChildList {
        added: Vec<NodeId>,
        removed: Vec<NodeId>,
        previous_sibling: Option<NodeId>,
        next_sibling: Option<NodeId>,
    },
    Attribute(String),
    CharacterData,
}

struct Record {
    target: NodeId,
    change: Change,
    old_value: Option<String>,
}

impl Options {
    /// Whether a change is of interest, and whether its old value is too
    fn wants(&self, change: &Change) -> (bool, bool) {
        match change {
            Change::ChildList { .. } => (self.child_list, false),
            Change::Attribute(name) => {
                let filter = self.attribute_filter.as_ref();
                let is_wanted = self.attributes && filter.is_none_or(|names| names.contains(name));
                (is_wanted, self.attribute_old_value)
            }
            Change::CharacterData => (self.character_data, self.character_data_old_value),
        }
    }
}

fn is_observing(ctx: &DomCtx) -> bool {
    !ctx.state.borrow().mutation_observers.observers.is_empty()
}

/// The node and its ancestors
pub(crate) fn inclusive_ancestors(ctx: &DomCtx, node_id: NodeId) -> Vec<NodeId> {
    let doc = ctx.doc.borrow();
    let parent = |id: &NodeId| doc.get_node(*id).and_then(|node| node.parent);
    std::iter::successors(Some(node_id), parent).collect()
}

/// Whether an observer wants to know about changes to the children of `parent`
fn is_observing_children(ctx: &DomCtx, parent: NodeId) -> bool {
    if !is_observing(ctx) {
        return false;
    }
    let ancestors = inclusive_ancestors(ctx, parent);
    let state = ctx.state.borrow();
    let mut nodes = state
        .mutation_observers
        .observers
        .iter()
        .flat_map(|observer| &observer.nodes);
    nodes.any(|(node_id, options)| {
        options.child_list && (*node_id == parent || options.subtree && ancestors.contains(node_id))
    })
}

/// Give a change of `target` to the observers that want it
fn record(
    ctx: &DomCtx,
    target: NodeId,
    change: Change,
    old_value: Option<String>,
    context: &mut Context,
) {
    let ancestors = inclusive_ancestors(ctx, target);
    let mut state = ctx.state.borrow_mut();
    let registry = &mut state.mutation_observers;
    let mut is_recorded = false;
    for observer in &mut registry.observers {
        let mut is_wanted = false;
        let mut wants_old_value = false;
        for (node_id, options) in &observer.nodes {
            if *node_id == target || (options.subtree && ancestors.contains(node_id)) {
                let (wanted, old_value) = options.wants(&change);
                is_wanted |= wanted;
                wants_old_value |= wanted && old_value;
            }
        }
        if is_wanted {
            is_recorded = true;
            observer.records.push(Record {
                target,
                change: change.clone(),
                old_value: old_value.clone().filter(|_| wants_old_value),
            });
        }
    }
    if is_recorded && !std::mem::replace(&mut registry.is_scheduled, true) {
        drop(state);
        context.enqueue_job(PromiseJob::new(call_observers).into());
    }
}

/// Call the observers if records wait for them. For when jobs were dropped, which happens if
/// one of them runs into a limit of the runtime.
pub(super) fn reschedule(ctx: &DomCtx, context: &mut Context) {
    let mut state = ctx.state.borrow_mut();
    let registry = &mut state.mutation_observers;
    let mut observers = registry.observers.iter();
    registry.is_scheduled = observers.any(|observer| !observer.records.is_empty());
    if registry.is_scheduled {
        drop(state);
        context.enqueue_job(PromiseJob::new(call_observers).into());
    }
}

fn sibling(doc: &BaseDocument, node_id: NodeId, offset: isize) -> Option<NodeId> {
    let parent = doc.get_node(doc.get_node(node_id)?.parent?)?;
    let index = parent.index_of_child(node_id)?;
    let index = index.checked_add_signed(offset)?;
    parent.children.get(index).copied()
}

/// Remove nodes from their parents. The nodes are not dropped, so that JS wrappers
/// referencing them remain valid.
pub(crate) fn detach(ctx: &DomCtx, node_ids: &[NodeId], context: &mut Context) {
    for &node_id in node_ids {
        let parent = ctx.doc.borrow().get_node(node_id).and_then(|n| n.parent);
        if let Some(parent) = parent {
            replace(ctx, parent, node_id, &[], context);
        }
    }
}

/// Insert nodes that have no parent as children of `parent`, before `next` or at the end
pub(crate) fn insert(
    ctx: &DomCtx,
    parent: NodeId,
    next: Option<NodeId>,
    node_ids: &[NodeId],
    context: &mut Context,
) {
    if node_ids.is_empty() {
        return;
    }
    let change = is_observing_children(ctx, parent).then(|| {
        let doc = ctx.doc.borrow();
        let previous_sibling = match next {
            Some(next) => sibling(&doc, next, -1),
            None => doc
                .get_node(parent)
                .and_then(|node| node.children.last().copied()),
        };
        Change::ChildList {
            added: node_ids.to_vec(),
            removed: Vec::new(),
            previous_sibling,
            next_sibling: next,
        }
    });
    {
        let mut doc = ctx.doc.borrow_mut();
        let mut mutr = doc.mutate();
        match next {
            Some(next) => mutr.insert_nodes_before(next, node_ids),
            None => mutr.append_children(parent, node_ids),
        }
    }
    if let Some(change) = change {
        record(ctx, parent, change, None, context);
    }
}

/// Put nodes that have no parent in the place of `old`, a child of `parent`
pub(crate) fn replace(
    ctx: &DomCtx,
    parent: NodeId,
    old: NodeId,
    node_ids: &[NodeId],
    context: &mut Context,
) {
    let change = is_observing_children(ctx, parent).then(|| {
        let doc = ctx.doc.borrow();
        Change::ChildList {
            added: node_ids.to_vec(),
            removed: vec![old],
            previous_sibling: sibling(&doc, old, -1),
            next_sibling: sibling(&doc, old, 1),
        }
    });
    {
        let mut doc = ctx.doc.borrow_mut();
        let mut mutr = doc.mutate();
        if !node_ids.is_empty() {
            mutr.insert_nodes_before(old, node_ids);
        }
        mutr.remove_node(old);
    }
    if let Some(change) = change {
        record(ctx, parent, change, None, context);
    }
}

/// Replace all children of `parent` with those that `add` adds
pub(crate) fn replace_all(
    ctx: &DomCtx,
    parent: NodeId,
    context: &mut Context,
    add: impl FnOnce(&mut DocumentMutator<'_>),
) {
    let is_observing = is_observing_children(ctx, parent);
    let (added, removed) = {
        let mut doc = ctx.doc.borrow_mut();
        let mut mutr = doc.mutate();
        // Detach (rather than drop) the children so that JS wrappers referencing them
        // remain valid
        let removed = mutr.child_ids(parent);
        for child_id in &removed {
            mutr.remove_node(*child_id);
        }
        add(&mut mutr);
        if !is_observing {
            return;
        }
        (mutr.child_ids(parent), removed)
    };
    if !added.is_empty() || !removed.is_empty() {
        let change = Change::ChildList {
            added: added.to_vec(),
            removed: removed.to_vec(),
            previous_sibling: None,
            next_sibling: None,
        };
        record(ctx, parent, change, None, context);
    }
}

/// Report that an attribute was set or removed
pub(crate) fn attribute_changed(
    ctx: &DomCtx,
    node_id: NodeId,
    name: &str,
    old_value: Option<String>,
    context: &mut Context,
) {
    if is_observing(ctx) {
        let change = Change::Attribute(name.to_string());
        record(ctx, node_id, change, old_value, context);
    }
}

/// Set the text of a text node or comment
pub(crate) fn set_character_data(ctx: &DomCtx, node_id: NodeId, text: &str, context: &mut Context) {
    let old_value = {
        let doc = ctx.doc.borrow();
        doc.get_node(node_id).map(|node| match &node.data {
            blitz_dom::node::NodeData::Comment { contents } => contents.clone(),
            _ => node.text_content(),
        })
    };
    ctx.doc.borrow_mut().mutate().set_node_text(node_id, text);
    if is_observing(ctx) {
        record(ctx, node_id, Change::CharacterData, old_value, context);
    }
}

/// The microtask that calls the observers that have records
fn call_observers(context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let observers: Vec<JsObject> = {
        let mut state = ctx.state.borrow_mut();
        let registry = &mut state.mutation_observers;
        registry.is_scheduled = false;
        let observers = registry.observers.iter();
        observers.map(|observer| observer.object.clone()).collect()
    };
    for object in observers {
        // Taken one by one, since a callback may disconnect another observer
        let call = {
            let mut state = ctx.state.borrow_mut();
            let mut observers = state.mutation_observers.observers.iter_mut();
            observers
                .find(|observer| JsObject::equals(&observer.object, &object))
                .filter(|observer| !observer.records.is_empty())
                .map(|observer| {
                    let records = std::mem::take(&mut observer.records);
                    (observer.callback.clone(), records)
                })
        };
        let Some((callback, records)) = call else {
            continue;
        };
        let observer: JsValue = object.into();
        let records = records_to_js(&ctx, records, context);
        if let Err(error) = callback.call(&observer, &[records, observer.clone()], context) {
            report_js_error(&ctx, context, "MutationObserver callback", &error);
        }
    }
    Ok(JsValue::undefined())
}

fn records_to_js(ctx: &DomCtx, records: Vec<Record>, context: &mut Context) -> JsValue {
    let nodes = |node_ids: Vec<NodeId>, context: &mut Context| -> JsValue {
        let nodes: Vec<JsValue> = node_ids
            .into_iter()
            .map(|node_id| node_or_null(ctx, Some(node_id), context))
            .collect();
        JsArray::from_iter(nodes, context).into()
    };
    let records: Vec<JsValue> = records
        .into_iter()
        .map(|record| {
            let (mut added, mut removed) = (Vec::new(), Vec::new());
            let (mut previous_sibling, mut next_sibling) = (None, None);
            let mut attribute_name = JsValue::null();
            let record_type = match record.change {
                Change::ChildList {
                    added: added_nodes,
                    removed: removed_nodes,
                    previous_sibling: previous,
                    next_sibling: next,
                } => {
                    (added, removed) = (added_nodes, removed_nodes);
                    (previous_sibling, next_sibling) = (previous, next);
                    "childList"
                }
                Change::Attribute(name) => {
                    attribute_name = js_str(&name);
                    "attributes"
                }
                Change::CharacterData => "characterData",
            };
            let old_value = record.old_value.map_or(JsValue::null(), |old| js_str(&old));
            let fields = [
                ("type", js_str(record_type)),
                ("target", node_or_null(ctx, Some(record.target), context)),
                ("addedNodes", nodes(added, context)),
                ("removedNodes", nodes(removed, context)),
                (
                    "previousSibling",
                    node_or_null(ctx, previous_sibling, context),
                ),
                ("nextSibling", node_or_null(ctx, next_sibling, context)),
                ("attributeName", attribute_name),
                ("attributeNamespace", JsValue::null()),
                ("oldValue", old_value),
            ];
            let object = JsObject::with_object_proto(context.intrinsics());
            for (name, value) in fields {
                define_value(&object, name, value, context);
            }
            object.into()
        })
        .collect();
    JsArray::from_iter(records, context).into()
}

fn observer_arg(args: &[JsValue]) -> JsResult<JsObject> {
    let observer = args.first().and_then(|value| value.as_object());
    observer.ok_or_else(|| {
        JsNativeError::typ()
            .with_message("not a MutationObserver")
            .into()
    })
}

/// `__blitz_observe_mutations(observer, callback, node, options)`, with complete options
pub(super) fn observe(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let object = observer_arg(args)?;
    let (Some(callback), Some(node), Some(options)) = (
        args.get(1).and_then(|value| value.as_object()),
        args.get(2),
        args.get(3).and_then(|value| value.as_object()),
    ) else {
        return Err(JsNativeError::typ()
            .with_message("missing arguments")
            .into());
    };
    let node_id = this_node_id(node)?;

    let mut flag = |name: &str| -> JsResult<bool> {
        Ok(options.get(JsString::from(name), context)?.to_boolean())
    };
    let mut options = Options {
        child_list: flag("childList")?,
        attributes: flag("attributes")?,
        character_data: flag("characterData")?,
        subtree: flag("subtree")?,
        attribute_old_value: flag("attributeOldValue")?,
        character_data_old_value: flag("characterDataOldValue")?,
        attribute_filter: None,
    };
    if let Some(names) = args[3]
        .as_object()
        .map(|options| options.get(js_string!("attributeFilter"), context))
        .transpose()?
        .and_then(|names| names.as_object())
    {
        let names = JsArray::from_object(names)?;
        let mut filter = Vec::new();
        for index in 0..names.length(context)? {
            filter.push(to_rust_string(&names.get(index, context)?, context)?);
        }
        options.attribute_filter = Some(filter);
    }

    let mut state = ctx.state.borrow_mut();
    let observers = &mut state.mutation_observers.observers;
    let index = observers
        .iter()
        .position(|observer| JsObject::equals(&observer.object, &object));
    let index = index.unwrap_or_else(|| {
        observers.push(Observer {
            object,
            callback,
            nodes: Vec::new(),
            records: Vec::new(),
        });
        observers.len() - 1
    });
    // Observing a node again replaces the options
    let nodes = &mut observers[index].nodes;
    nodes.retain(|(observed, _)| *observed != node_id);
    nodes.push((node_id, options));
    Ok(JsValue::undefined())
}

/// `__blitz_disconnect_mutations(observer)`
pub(super) fn disconnect(
    _: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let object = observer_arg(args)?;
    let mut state = ctx.state.borrow_mut();
    let observers = &mut state.mutation_observers.observers;
    observers.retain(|observer| !JsObject::equals(&observer.object, &object));
    Ok(JsValue::undefined())
}

/// `__blitz_take_mutation_records(observer)`
pub(super) fn take_records(
    _: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let object = observer_arg(args)?;
    let records = {
        let mut state = ctx.state.borrow_mut();
        let mut observers = state.mutation_observers.observers.iter_mut();
        observers
            .find(|observer| JsObject::equals(&observer.object, &object))
            .map(|observer| std::mem::take(&mut observer.records))
            .unwrap_or_default()
    };
    Ok(records_to_js(&ctx, records, context))
}
