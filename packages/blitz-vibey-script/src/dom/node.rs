//! The `Node` (and `CharacterData`) prototypes: tree structure, tree mutation,
//! text content and event listener registration.

use blitz_dom::NodeId;
use blitz_dom::node::NodeData;
use boa_engine::object::JsObject;
use boa_engine::object::builtins::JsArray;
use boa_engine::value::JsValue;
use boa_engine::{Context, JsNativeError, JsResult};

use super::{
    define_accessor, define_method, dom_ctx, js_str, node_id_of_value, node_or_null, node_wrapper,
    this_node_id, to_rust_string,
};
use crate::state::Listener;

pub(crate) fn init_node_proto(proto: &JsObject, context: &mut Context) {
    define_accessor(proto, "nodeType", Some(node_type), None, context);
    define_accessor(proto, "nodeName", Some(node_name), None, context);
    define_accessor(proto, "parentNode", Some(parent_node), None, context);
    define_accessor(proto, "parentElement", Some(parent_node), None, context);
    define_accessor(proto, "childNodes", Some(child_nodes), None, context);
    define_accessor(proto, "firstChild", Some(first_child), None, context);
    define_accessor(proto, "lastChild", Some(last_child), None, context);
    define_accessor(
        proto,
        "previousSibling",
        Some(previous_sibling),
        None,
        context,
    );
    define_accessor(proto, "nextSibling", Some(next_sibling), None, context);
    define_accessor(proto, "isConnected", Some(is_connected), None, context);
    define_accessor(proto, "ownerDocument", Some(owner_document), None, context);
    define_accessor(
        proto,
        "textContent",
        Some(text_content),
        Some(set_text_content),
        context,
    );
    define_accessor(
        proto,
        "nodeValue",
        Some(node_value),
        Some(set_node_value),
        context,
    );

    define_method(proto, "appendChild", 1, append_child, context);
    define_method(proto, "insertBefore", 2, insert_before, context);
    define_method(proto, "removeChild", 1, remove_child, context);
    define_method(proto, "replaceChild", 2, replace_child, context);
    define_method(proto, "remove", 0, remove, context);
    // ChildNode mixin
    define_method(proto, "before", 1, before, context);
    define_method(proto, "after", 1, after, context);
    define_method(proto, "replaceWith", 1, replace_with, context);
    define_method(proto, "hasChildNodes", 0, has_child_nodes, context);
    define_method(proto, "contains", 1, contains, context);
    define_method(proto, "cloneNode", 1, clone_node, context);
    define_method(proto, "addEventListener", 2, add_event_listener, context);
    define_method(
        proto,
        "removeEventListener",
        2,
        remove_event_listener,
        context,
    );
}

pub(crate) fn init_character_data_proto(proto: &JsObject, context: &mut Context) {
    define_accessor(
        proto,
        "data",
        Some(node_value),
        Some(set_node_value),
        context,
    );
}

// === Read-only tree structure ===

fn node_type(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let doc = ctx.doc.borrow();
    let node_type = match doc.get_node(node_id).map(|node| &node.data) {
        Some(NodeData::Document(_)) => 9,
        Some(NodeData::Element(_)) if is_fragment(&doc, node_id) => 11,
        Some(NodeData::Element(_)) | Some(NodeData::AnonymousBlock(_)) => 1,
        Some(NodeData::Text(_)) => 3,
        Some(NodeData::Comment { .. }) => 8,
        None => 0,
    };
    Ok(JsValue::from(node_type))
}

fn node_name(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let doc = ctx.doc.borrow();
    let name = match doc.get_node(node_id).map(|node| &node.data) {
        Some(NodeData::Document(_)) => "#document".to_string(),
        // Fragments' special `#document-fragment` name is not uppercased
        Some(NodeData::Element(data)) if is_fragment(&doc, node_id) => data.name.local.to_string(),
        Some(NodeData::Element(data)) | Some(NodeData::AnonymousBlock(data)) => {
            data.name.local.to_uppercase()
        }
        Some(NodeData::Text(_)) => "#text".to_string(),
        Some(NodeData::Comment { .. }) => "#comment".to_string(),
        None => String::new(),
    };
    Ok(js_str(&name))
}

fn parent_node(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let parent_id = ctx
        .doc
        .borrow()
        .get_node(node_id)
        .and_then(|node| node.parent);
    Ok(node_or_null(&ctx, parent_id, context))
}

fn child_ids(ctx: &crate::state::DomCtx, node_id: NodeId) -> Vec<NodeId> {
    ctx.doc
        .borrow()
        .get_node(node_id)
        .map(|node| node.children.to_vec())
        .unwrap_or_default()
}

fn child_nodes(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let children = child_ids(&ctx, node_id);
    let wrappers: Vec<JsValue> = children
        .into_iter()
        .map(|child_id| node_wrapper(&ctx, child_id, context).into())
        .collect();
    Ok(JsArray::from_iter(wrappers, context).into())
}

fn first_child(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let child_id = ctx
        .doc
        .borrow()
        .get_node(node_id)
        .and_then(|node| node.children.first().copied());
    Ok(node_or_null(&ctx, child_id, context))
}

fn last_child(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let child_id = ctx
        .doc
        .borrow()
        .get_node(node_id)
        .and_then(|node| node.children.last().copied());
    Ok(node_or_null(&ctx, child_id, context))
}

fn sibling(ctx: &crate::state::DomCtx, node_id: NodeId, offset: isize) -> Option<NodeId> {
    let doc = ctx.doc.borrow();
    let node = doc.get_node(node_id)?;
    let parent = doc.get_node(node.parent?)?;
    let index = parent.index_of_child(node_id)?;
    let sibling_index = index.checked_add_signed(offset)?;
    parent.children.get(sibling_index).copied()
}

fn previous_sibling(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let sibling_id = sibling(&ctx, node_id, -1);
    Ok(node_or_null(&ctx, sibling_id, context))
}

fn next_sibling(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let sibling_id = sibling(&ctx, node_id, 1);
    Ok(node_or_null(&ctx, sibling_id, context))
}

fn is_connected(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let connected = ctx
        .doc
        .borrow()
        .get_node(node_id)
        .is_some_and(|node| node.flags.is_in_document());
    Ok(JsValue::from(connected))
}

fn owner_document(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let _ = this_node_id(this)?;
    let root_id = ctx.doc.borrow().root_node().id;
    Ok(node_or_null(&ctx, Some(root_id), context))
}

// === Text content ===

pub(crate) fn text_content(
    this: &JsValue,
    _: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let doc = ctx.doc.borrow();
    let text = doc
        .get_node(node_id)
        .map(|node| node.text_content())
        .unwrap_or_default();
    Ok(js_str(&text))
}

pub(crate) fn set_text_content(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let text = to_rust_string(args.first().unwrap_or(&JsValue::undefined()), context)?;

    let is_text_like = {
        let doc = ctx.doc.borrow();
        matches!(
            doc.get_node(node_id).map(|node| &node.data),
            Some(NodeData::Text(_)) | Some(NodeData::Comment { .. })
        )
    };

    let mut doc = ctx.doc.borrow_mut();
    let mut mutr = doc.mutate();
    if is_text_like {
        mutr.set_node_text(node_id, &text);
    } else {
        // Detach (rather than drop) any existing children so that JS wrappers
        // referencing them remain valid.
        for child_id in mutr.child_ids(node_id) {
            mutr.remove_node(child_id);
        }
        if !text.is_empty() {
            let text_id = mutr.create_text_node(&text);
            mutr.append_children(node_id, &[text_id]);
        }
    }
    Ok(JsValue::undefined())
}

fn node_value(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let doc = ctx.doc.borrow();
    match doc.get_node(node_id).map(|node| &node.data) {
        Some(NodeData::Text(data)) => Ok(js_str(&data.content)),
        Some(NodeData::Comment { .. }) => Ok(js_str("")),
        _ => Ok(JsValue::null()),
    }
}

fn set_node_value(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let text = to_rust_string(args.first().unwrap_or(&JsValue::undefined()), context)?;
    let mut doc = ctx.doc.borrow_mut();
    doc.mutate().set_node_text(node_id, &text);
    Ok(JsValue::undefined())
}

// === Tree mutation ===

fn arg_node_id(args: &[JsValue], index: usize) -> JsResult<NodeId> {
    args.get(index).and_then(node_id_of_value).ok_or_else(|| {
        JsNativeError::typ()
            .with_message("argument is not a DOM node")
            .into()
    })
}

/// Run the `<script>` elements in the subtrees at `roots` that inserting them connected to the document and that
/// have not run before, in tree order: a classic script inserted by JS runs when it is first connected (the HTML
/// spec's "prepare the script element"). Scripts inside `<template>` contents are never connected, so never run.
/// `innerHTML` marks its scripts started (`mark_scripts_started`), so they never run, even when moved later.
pub(crate) fn run_inserted_scripts(
    ctx: &crate::state::DomCtx,
    roots: &[NodeId],
    context: &mut Context,
) {
    use boa_engine::Source;
    // The scripts in the inserted subtrees, in tree order. Each is prepared in turn (below): an earlier one can
    // remove or change a later one before its turn, as in a browser.
    let candidates: Vec<NodeId> = {
        let doc = ctx.doc.borrow();
        let mut found = Vec::new();
        for &root in roots {
            let mut stack = vec![root];
            // A visited set: a node appended into its own descendant leaves a cycle in the tree.
            let mut seen = std::collections::HashSet::new();
            while let Some(id) = stack.pop() {
                if !seen.insert(id) {
                    continue;
                }
                let Some(node) = doc.get_node(id) else {
                    continue;
                };
                if node
                    .element_data()
                    .is_some_and(|element| element.name.local == blitz_dom::local_name!("script"))
                {
                    found.push(id);
                    continue;
                }
                stack.extend(node.children.iter().rev().copied());
            }
        }
        found
    };
    for id in candidates {
        // "Prepare the script element": only a connected classic script that hasn't started runs, with the
        // attributes and text it has now.
        let prepared = {
            let doc = ctx.doc.borrow();
            let document_id = doc.root_node().id;
            let mut seen = std::collections::HashSet::new();
            let mut at = id;
            let connected = loop {
                if at == document_id {
                    break true;
                }
                if !seen.insert(at) {
                    break false;
                }
                match doc.get_node(at).and_then(|node| node.parent) {
                    Some(parent) => at = parent,
                    None => break false,
                }
            };
            let node = doc.get_node(id);
            match node.and_then(|node| node.element_data().map(|element| (node, element))) {
                Some((node, element))
                    if connected
                        && crate::script_type::script_kind(element)
                            == Some(crate::script_type::ScriptKind::Classic)
                        && ctx.state.borrow_mut().started_scripts.insert(id) =>
                {
                    Some((
                        element
                            .attr(blitz_dom::local_name!("src"))
                            .map(str::to_string),
                        node.text_content(),
                    ))
                }
                _ => None,
            }
        };
        let Some((src, text)) = prepared else {
            continue;
        };
        let (code, what) = match src {
            Some(src) => {
                let (base_url, fetcher) = {
                    let state = ctx.state.borrow();
                    (state.base_url.clone(), state.fetcher.clone())
                };
                let url = match &base_url {
                    Some(base) => base.join(&src).ok(),
                    None => url::Url::parse(&src).ok(),
                };
                let fetched = match (url, fetcher) {
                    (Some(url), Some(fetcher))
                        if crate::fetch::document_may_load(base_url.as_ref(), &url) =>
                    {
                        fetcher
                            .borrow()
                            .fetch(&url)
                            .map_err(|error| format!("failed to fetch script {url}: {error}"))
                    }
                    _ => Err(format!("could not load inserted script {src:?}")),
                };
                match fetched {
                    Ok(code) => (code, src),
                    Err(message) => {
                        ctx.state.borrow_mut().record_error(message);
                        continue;
                    }
                }
            }
            None => (text, "<inserted script>".to_string()),
        };
        if let Err(error) = context.eval(Source::from_bytes(&code)) {
            crate::runtime::report_js_error(ctx, context, &what, &error);
        }
    }
}

/// Marks every `<script>` under `root` as started, so it never runs: HTML's fragment parsing algorithm (`innerHTML`,
/// `outerHTML`) marks the scripts it creates "already started".
pub(crate) fn mark_scripts_started(ctx: &crate::state::DomCtx, root: NodeId) {
    let doc = ctx.doc.borrow();
    let mut state = ctx.state.borrow_mut();
    let mut stack = vec![root];
    let mut seen = std::collections::HashSet::new();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        if node
            .element_data()
            .is_some_and(|element| element.name.local == blitz_dom::local_name!("script"))
        {
            state.started_scripts.insert(id);
        }
        stack.extend(node.children.iter().copied());
    }
}

fn append_child(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let parent_id = this_node_id(this)?;
    let child_id = arg_node_id(args, 0)?;
    // Inserting a DocumentFragment moves its children
    let node_ids = insertable_node_ids(&ctx, child_id);

    let mut doc = ctx.doc.borrow_mut();
    let mut mutr = doc.mutate();
    // Detach from any current parent first. This also makes "move to end of
    // same parent" operations behave correctly.
    detach_all(&mut mutr, &node_ids);
    mutr.append_children(parent_id, &node_ids);
    drop(mutr);
    drop(doc);
    run_inserted_scripts(&ctx, &node_ids, context);

    Ok(args[0].clone())
}

fn insert_before(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let parent_id = this_node_id(this)?;
    let new_id = arg_node_id(args, 0)?;

    // A null/undefined reference node means "append"
    let ref_arg = args.get(1).cloned().unwrap_or_default();
    let ref_id = if ref_arg.is_null_or_undefined() {
        None
    } else {
        Some(arg_node_id(args, 1)?)
    };

    // Inserting a node before itself is a no-op
    if ref_id == Some(new_id) {
        return Ok(args[0].clone());
    }

    // Inserting a DocumentFragment moves its children
    let node_ids = insertable_node_ids(&ctx, new_id);

    {
        let mut doc = ctx.doc.borrow_mut();
        let mut mutr = doc.mutate();
        detach_all(&mut mutr, &node_ids);
        match ref_id {
            Some(ref_id) if mutr.node_has_parent(ref_id) => {
                mutr.insert_nodes_before(ref_id, &node_ids);
            }
            _ => mutr.append_children(parent_id, &node_ids),
        }
    }
    run_inserted_scripts(&ctx, &node_ids, context);
    Ok(args[0].clone())
}

fn remove_child(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let _parent_id = this_node_id(this)?;
    let child_id = arg_node_id(args, 0)?;

    let mut doc = ctx.doc.borrow_mut();
    // Note: the node is detached rather than dropped so that JS wrappers
    // referencing it (or its descendants) remain valid.
    doc.mutate().remove_node(child_id);
    Ok(args[0].clone())
}

fn replace_child(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let parent_id = this_node_id(this)?;
    let new_id = arg_node_id(args, 0)?;
    let old_id = arg_node_id(args, 1)?;

    {
        let doc = ctx.doc.borrow();
        let mut ancestor_id = Some(parent_id);
        while let Some(id) = ancestor_id {
            if id == new_id {
                return Err(super::dom_exception(
                    context,
                    "HierarchyRequestError",
                    "the new child is an inclusive ancestor of this node",
                ));
            }
            ancestor_id = doc.get_node(id).and_then(|node| node.parent);
        }
        if doc.get_node(old_id).and_then(|node| node.parent) != Some(parent_id) {
            return Err(super::dom_exception(
                context,
                "NotFoundError",
                "the node to be replaced is not a child of this node",
            ));
        }
    }

    if new_id != old_id {
        // Inserting a DocumentFragment moves its children
        let node_ids = insertable_node_ids(&ctx, new_id);

        {
            let mut doc = ctx.doc.borrow_mut();
            let mut mutr = doc.mutate();
            detach_all(&mut mutr, &node_ids);
            mutr.insert_nodes_before(old_id, &node_ids);
            mutr.remove_node(old_id);
        }
        run_inserted_scripts(&ctx, &node_ids, context);
    }
    Ok(args[1].clone())
}

fn remove(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let mut doc = ctx.doc.borrow_mut();
    let mut mutr = doc.mutate();
    if mutr.node_has_parent(node_id) {
        mutr.remove_node(node_id);
    }
    Ok(JsValue::undefined())
}

// === DocumentFragment support ===

/// Is the node a DocumentFragment (e.g. a `<template>`'s contents, or created
/// with `document.createDocumentFragment()`)? Fragments are represented as
/// detached elements with the special name `#document-fragment`.
pub(crate) fn is_fragment(doc: &blitz_dom::BaseDocument, node_id: NodeId) -> bool {
    doc.get_node(node_id)
        .and_then(|node| node.element_data())
        .is_some_and(|element| &*element.name.local == "#document-fragment")
}

/// Resolve a node argument for insertion, per the DOM spec's "insert a node"
/// steps: DocumentFragments are expanded into (and their children detached
/// from) their children; other nodes insert as themselves.
fn insertable_node_ids(ctx: &crate::state::DomCtx, node_id: NodeId) -> Vec<NodeId> {
    let mut doc = ctx.doc.borrow_mut();
    if !is_fragment(&doc, node_id) {
        return vec![node_id];
    }
    let child_ids: Vec<NodeId> = doc
        .get_node(node_id)
        .map(|node| node.children.to_vec())
        .unwrap_or_default();
    let mut mutr = doc.mutate();
    for child_id in &child_ids {
        mutr.remove_node(*child_id);
    }
    child_ids
}

// === ParentNode / ChildNode mixin mutation helpers ===
//
// These accept any number of arguments, each either a node or a string
// (strings are converted to text nodes).

/// Convert the arguments of a ParentNode/ChildNode mutation method into node
/// ids, creating (detached) text nodes for string arguments and expanding
/// DocumentFragments into their children
fn arg_node_ids(
    ctx: &crate::state::DomCtx,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<Vec<NodeId>> {
    let mut node_ids = Vec::with_capacity(args.len());
    for arg in args {
        match node_id_of_value(arg) {
            Some(node_id) => node_ids.extend(insertable_node_ids(ctx, node_id)),
            None => {
                let text = to_rust_string(arg, context)?;
                node_ids.push(ctx.doc.borrow_mut().mutate().create_text_node(&text));
            }
        };
    }
    Ok(node_ids)
}

/// Detach (rather than drop) any already-parented nodes so that JS wrappers
/// referencing them remain valid
fn detach_all(mutr: &mut blitz_dom::DocumentMutator<'_>, node_ids: &[NodeId]) {
    for node_id in node_ids {
        if mutr.node_has_parent(*node_id) {
            mutr.remove_node(*node_id);
        }
    }
}

pub(crate) fn append(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let parent_id = this_node_id(this)?;
    let node_ids = arg_node_ids(&ctx, args, context)?;
    ctx.doc
        .borrow_mut()
        .mutate()
        .append_children(parent_id, &node_ids);
    run_inserted_scripts(&ctx, &node_ids, context);
    Ok(JsValue::undefined())
}

pub(crate) fn prepend(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let parent_id = this_node_id(this)?;
    let node_ids = arg_node_ids(&ctx, args, context)?;
    ctx.doc
        .borrow_mut()
        .mutate()
        .prepend_nodes(parent_id, &node_ids);
    run_inserted_scripts(&ctx, &node_ids, context);
    Ok(JsValue::undefined())
}

pub(crate) fn replace_children(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let parent_id = this_node_id(this)?;
    let node_ids = arg_node_ids(&ctx, args, context)?;
    ctx.doc
        .borrow_mut()
        .mutate()
        .replace_children(parent_id, &node_ids);
    run_inserted_scripts(&ctx, &node_ids, context);
    Ok(JsValue::undefined())
}

fn before(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let anchor_id = this_node_id(this)?;
    let node_ids = arg_node_ids(&ctx, args, context)?;
    ctx.doc
        .borrow_mut()
        .mutate()
        .before_node(anchor_id, &node_ids);
    run_inserted_scripts(&ctx, &node_ids, context);
    Ok(JsValue::undefined())
}

fn after(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let anchor_id = this_node_id(this)?;
    let node_ids = arg_node_ids(&ctx, args, context)?;
    ctx.doc
        .borrow_mut()
        .mutate()
        .after_node(anchor_id, &node_ids);
    run_inserted_scripts(&ctx, &node_ids, context);
    Ok(JsValue::undefined())
}

fn replace_with(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let anchor_id = this_node_id(this)?;
    let node_ids = arg_node_ids(&ctx, args, context)?;
    ctx.doc
        .borrow_mut()
        .mutate()
        .replace_with_nodes(anchor_id, &node_ids);
    run_inserted_scripts(&ctx, &node_ids, context);
    Ok(JsValue::undefined())
}

fn has_child_nodes(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let has_children = ctx
        .doc
        .borrow()
        .get_node(node_id)
        .is_some_and(|node| !node.children.is_empty());
    Ok(JsValue::from(has_children))
}

fn contains(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let Some(mut current) = args.first().and_then(node_id_of_value) else {
        return Ok(JsValue::from(false));
    };

    let doc = ctx.doc.borrow();
    loop {
        if current == node_id {
            return Ok(JsValue::from(true));
        }
        match doc.get_node(current).and_then(|node| node.parent) {
            Some(parent_id) => current = parent_id,
            None => return Ok(JsValue::from(false)),
        }
    }
}

fn clone_node(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let deep = args.first().map(JsValue::to_boolean).unwrap_or(false);

    enum CloneSrc {
        Element(blitz_dom::QualName, Vec<blitz_dom::Attribute>),
        Text(String),
        Other,
    }

    let new_node_id = {
        let mut doc = ctx.doc.borrow_mut();
        if deep {
            doc.mutate().deep_clone_node(node_id)
        } else {
            let src = match doc.get_node(node_id).map(|node| &node.data) {
                Some(NodeData::Element(data)) => {
                    CloneSrc::Element(data.name.clone(), data.attrs().to_vec())
                }
                Some(NodeData::Text(data)) => CloneSrc::Text(data.content.clone()),
                _ => CloneSrc::Other,
            };
            let mut mutr = doc.mutate();
            match src {
                CloneSrc::Element(name, attrs) => mutr.create_element(name, attrs),
                CloneSrc::Text(content) => mutr.create_text_node(&content),
                CloneSrc::Other => mutr.create_comment_node(""),
            }
        }
    };

    // A clone of a script that has started is started too (HTML's "cloning steps" copy the flag), so a copy of
    // a script that already ran never runs again.
    {
        let doc = ctx.doc.borrow();
        let mut state = ctx.state.borrow_mut();
        let mut pairs = vec![(node_id, new_node_id)];
        while let Some((source, copy)) = pairs.pop() {
            if state.started_scripts.contains(&source) {
                state.started_scripts.insert(copy);
            }
            if !deep {
                continue;
            }
            let (Some(source), Some(copy)) = (doc.get_node(source), doc.get_node(copy)) else {
                continue;
            };
            pairs.extend(
                source
                    .children
                    .iter()
                    .copied()
                    .zip(copy.children.iter().copied()),
            );
        }
    }

    Ok(node_wrapper(&ctx, new_node_id, context).into())
}

// === Event listeners ===

fn add_event_listener(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let event_type = to_rust_string(args.first().unwrap_or(&JsValue::undefined()), context)?;
    let Some(callback) = args.get(1).and_then(|value| value.as_object()) else {
        return Ok(JsValue::undefined());
    };
    if !callback.is_callable() {
        return Ok(JsValue::undefined());
    }

    // Parse options (bool `capture` or `{ capture, once }`)
    let mut capture = false;
    let mut once = false;
    match args.get(2) {
        Some(options) if options.is_object() => {
            let options = options.as_object().unwrap();
            capture = options
                .get(boa_engine::js_string!("capture"), context)?
                .to_boolean();
            once = options
                .get(boa_engine::js_string!("once"), context)?
                .to_boolean();
        }
        Some(options) => capture = options.to_boolean(),
        None => {}
    }

    let mut state = ctx.state.borrow_mut();
    let listeners = state
        .node_listeners
        .entry(node_id)
        .or_default()
        .entry(event_type)
        .or_default();

    // Duplicate listeners (same callback + capture flag) are ignored
    if !listeners
        .iter()
        .any(|l| JsObject::equals(&l.callback, &callback) && l.capture == capture)
    {
        listeners.push(Listener {
            callback,
            capture,
            once,
        });
    }

    Ok(JsValue::undefined())
}

fn remove_event_listener(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let event_type = to_rust_string(args.first().unwrap_or(&JsValue::undefined()), context)?;
    let Some(callback) = args.get(1).and_then(|value| value.as_object()) else {
        return Ok(JsValue::undefined());
    };

    let capture = match args.get(2) {
        Some(options) if options.is_object() => options
            .as_object()
            .unwrap()
            .get(boa_engine::js_string!("capture"), context)?
            .to_boolean(),
        Some(options) => options.to_boolean(),
        None => false,
    };

    let mut state = ctx.state.borrow_mut();
    if let Some(listeners) = state
        .node_listeners
        .get_mut(&node_id)
        .and_then(|map| map.get_mut(&event_type))
    {
        listeners.retain(|l| !(JsObject::equals(&l.callback, &callback) && l.capture == capture));
    }

    Ok(JsValue::undefined())
}
