//! Element text, HTML serialization, template content, and style access.

use crate::dom::node::is_fragment;
use crate::dom::{dom_ctx, node_id_of_value, this_node_id};
use crate::dom::{dom_exception, js_str, node_wrapper, qual_name, to_rust_string};
use crate::state::DomCtx;
use blitz_dom::{NodeId, local_name};
use boa_engine::object::JsObject;
use boa_engine::{Context, JsNativeError, JsResult, JsValue};

pub(super) fn get_inner_text(
    this: &JsValue,
    _: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let mut doc = ctx.doc.borrow_mut();
    doc.resolve_at_frame_time();
    let text = doc
        .get_node(node_id)
        .map(crate::inner_text::inner_text)
        .unwrap_or_default();
    Ok(js_str(&text))
}

// === Style ===

pub(super) fn get_style(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let proto = ctx.state.borrow().protos().style.clone();
    let obj = JsObject::from_proto_and_data(Some(proto), crate::dom::NodeRef { node_id });
    Ok(crate::dom::wrap_style_object(obj, context))
}

/// `HTMLStyleElement.sheet` / `HTMLLinkElement.sheet`: the `CSSStyleSheet`
/// object (built by the JS bootstrap) for the element's stylesheet, or `null`
pub(super) fn get_sheet(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    this_node_id(this)?;
    let sheet = crate::dom::call_js_helper(
        "__blitz_sheet_for_node",
        std::slice::from_ref(this),
        context,
    )?;
    Ok(if sheet.is_undefined() {
        JsValue::null()
    } else {
        sheet
    })
}

// === innerHTML / outerHTML ===

pub(super) fn get_inner_html(
    this: &JsValue,
    _: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let doc = ctx.doc.borrow();
    let mut html = String::new();
    if let Some(node) = doc.get_node(node_id) {
        for child_id in &node.children {
            if let Some(child) = doc.get_node(*child_id) {
                child.write_outer_html(&mut html);
            }
        }
    }
    Ok(js_str(&html))
}

pub(super) fn set_inner_html(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let html = to_rust_string(args.first().unwrap_or(&JsValue::undefined()), context)?;

    let mut doc = ctx.doc.borrow_mut();
    let mut mutr = doc.mutate();
    // Detach (rather than drop) any existing children so that JS wrappers
    // referencing them remain valid.
    for child_id in mutr.child_ids(node_id) {
        mutr.remove_node(child_id);
    }
    mutr.set_inner_html(node_id, &html);
    Ok(JsValue::undefined())
}

// === insertAdjacentHTML / insertAdjacentElement / insertAdjacentText ===

/// The first argument of the `insertAdjacent*` methods
#[derive(Clone, Copy, PartialEq)]
enum Position {
    BeforeBegin,
    AfterBegin,
    BeforeEnd,
    AfterEnd,
}

impl Position {
    fn from_args(args: &[JsValue], context: &mut Context) -> JsResult<Self> {
        let position = to_rust_string(args.first().unwrap_or(&JsValue::undefined()), context)?;
        match position.to_ascii_lowercase().as_str() {
            "beforebegin" => Ok(Self::BeforeBegin),
            "afterbegin" => Ok(Self::AfterBegin),
            "beforeend" => Ok(Self::BeforeEnd),
            "afterend" => Ok(Self::AfterEnd),
            _ => Err(dom_exception(
                context,
                "SyntaxError",
                "The position is not 'beforebegin', 'afterbegin', 'beforeend' or 'afterend'",
            )),
        }
    }

    fn is_outside(self) -> bool {
        matches!(self, Self::BeforeBegin | Self::AfterEnd)
    }

    /// Insert `nodes` (nodes or strings) here with the method of `element` that does it
    fn insert(self, element: &JsValue, nodes: &[JsValue], context: &mut Context) -> JsResult<()> {
        use crate::dom::node;
        match self {
            Self::BeforeBegin => node::before(element, nodes, context),
            Self::AfterBegin => node::prepend(element, nodes, context),
            Self::BeforeEnd => node::append(element, nodes, context),
            Self::AfterEnd => node::after(element, nodes, context),
        }?;
        Ok(())
    }
}

fn parent_id(ctx: &DomCtx, node_id: NodeId) -> Option<NodeId> {
    ctx.doc.borrow().get_node(node_id)?.parent
}

pub(super) fn insert_adjacent_html(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let position = Position::from_args(args, context)?;
    let html = to_rust_string(args.get(1).unwrap_or(&JsValue::undefined()), context)?;

    // The element whose content the markup becomes decides how it is parsed
    let parsed_in = if position.is_outside() {
        let parent = parent_id(&ctx, node_id);
        let document_id = ctx.doc.borrow().root_node().id;
        match parent {
            Some(parent) if parent != document_id => parent,
            _ => {
                return Err(dom_exception(
                    context,
                    "NoModificationAllowedError",
                    "The element has no parent element",
                ));
            }
        }
    } else {
        node_id
    };
    let nodes: Vec<JsValue> = parse_fragment(&ctx, parsed_in, &html)
        .into_iter()
        .map(|node_id| node_wrapper(&ctx, node_id, context).into())
        .collect();
    position.insert(this, &nodes, context)?;
    Ok(JsValue::undefined())
}

/// Parse markup as the content of an element like `context_id`, into nodes without a parent
fn parse_fragment(ctx: &DomCtx, context_id: NodeId, html: &str) -> Vec<NodeId> {
    let mut doc = ctx.doc.borrow_mut();
    let name = doc
        .get_node(context_id)
        .and_then(|node| node.element_data())
        .map(|element| element.name.clone())
        // In `<html>` the parser would add a `<head>` and a `<body>`
        .filter(|name| name.local != local_name!("html"))
        .unwrap_or_else(|| qual_name("body"));
    let mut mutr = doc.mutate();
    let container = mutr.create_element(name, Vec::new());
    mutr.set_inner_html(container, html);
    let node_ids = mutr.child_ids(container).to_vec();
    for node_id in &node_ids {
        mutr.remove_node(*node_id);
    }
    mutr.remove_and_drop_node(container);
    node_ids
}

pub(super) fn insert_adjacent_element(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let position = Position::from_args(args, context)?;
    let element = args.get(1).cloned().unwrap_or_default();
    let is_element = node_id_of_value(&element).is_some_and(|node_id| {
        let doc = ctx.doc.borrow();
        !is_fragment(&doc, node_id) && doc.get_node(node_id).is_some_and(|node| node.is_element())
    });
    if !is_element {
        return Err(JsNativeError::typ()
            .with_message("insertAdjacentElement: argument 2 is not an Element")
            .into());
    }
    insert_adjacent(position, this, element, context)
}

pub(super) fn insert_adjacent_text(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let position = Position::from_args(args, context)?;
    let text = to_rust_string(args.get(1).unwrap_or(&JsValue::undefined()), context)?;
    insert_adjacent(position, this, js_str(&text), context)?;
    Ok(JsValue::undefined())
}

/// Insert a node or text and return it, or `null` if there is no parent to insert it into
fn insert_adjacent(
    position: Position,
    this: &JsValue,
    node: JsValue,
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    if position.is_outside() {
        let document_id = ctx.doc.borrow().root_node().id;
        match parent_id(&ctx, this_node_id(this)?) {
            None => return Ok(JsValue::null()),
            Some(parent) if parent == document_id => {
                return Err(dom_exception(
                    context,
                    "HierarchyRequestError",
                    "The document can't have another element or text",
                ));
            }
            Some(_) => {}
        }
    }
    position.insert(this, std::slice::from_ref(&node), context)?;
    Ok(node)
}

/// `HTMLTemplateElement.content`: the template's inert contents fragment.
/// Returns `undefined` for non-template elements.
pub(super) fn get_content(
    this: &JsValue,
    _: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;

    let is_template = ctx
        .doc
        .borrow()
        .get_node(node_id)
        .and_then(|node| node.element_data())
        .is_some_and(|element| element.name.local == blitz_dom::local_name!("template"));
    if !is_template {
        return Ok(JsValue::undefined());
    }

    // Lazily create the contents fragment for templates created by script
    let contents_id = ctx.doc.borrow_mut().mutate().template_contents(node_id);
    Ok(node_wrapper(&ctx, contents_id, context).into())
}

pub(super) fn get_outer_html(
    this: &JsValue,
    _: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let node_id = this_node_id(this)?;
    let doc = ctx.doc.borrow();
    let html = doc
        .get_node(node_id)
        .map(|node| node.outer_html())
        .unwrap_or_default();
    Ok(js_str(&html))
}
