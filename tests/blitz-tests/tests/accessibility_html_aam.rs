use html_aam::{
    Display, Document, NodeData, NodeEntry, NodeId,
    accesskit::{Node as AccessKitNode, NodeId as AccessKitNodeId, Role, TreeUpdate},
};
use rstest::rstest;
use test_that::prelude::*;

fn attrs(attributes: &[(&str, &str)]) -> Vec<(String, String)> {
    attributes
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

fn push_element(
    document: &mut Document,
    parent: NodeId,
    tag: &str,
    attributes: &[(&str, &str)],
) -> NodeId {
    document.push_child(
        parent,
        NodeEntry::element(tag, attrs(attributes)).with_style(false, Display::INLINE),
    )
}

fn push_text(document: &mut Document, parent: NodeId, text: &str) -> NodeId {
    document.push_child(parent, NodeEntry::text(text.to_string()))
}

fn node(tree: &TreeUpdate, id: NodeId) -> &AccessKitNode {
    let id = AccessKitNodeId(id.0);
    &tree
        .nodes
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .unwrap_or_else(|| panic!("missing node {id:?}"))
        .1
}

fn role(tag: &str, attributes: &[(&str, &str)]) -> Role {
    let mut document = Document::new();
    let root = document.root_node_id();
    let id = document.push_child(
        root,
        NodeEntry::element(tag, attrs(attributes)).with_style(false, Display::INLINE),
    );
    node(&document.build_accessibility_tree(), id).role()
}

#[rstest]
#[case::description_list("dl", &[], Role::DescriptionList)]
#[case::list_box_option("option", &[], Role::ListBoxOption)]
#[case::disclosure_triangle("summary", &[], Role::DisclosureTriangle)]
fn maps_additional_html_aam_roles(
    #[case] tag: &str,
    #[case] attributes: &[(&str, &str)],
    #[case] expected: Role,
) -> TestResult<()> {
    verify_that!(role(tag, attributes), eq(expected))
        .with_failure_message(|| format!("<{tag} {attributes:?}>"))
}

#[rstest]
#[case::inline("inline", "OneTwo")]
#[case::inline_flow("inline flow", "OneTwo")]
#[case::inline_list_item("inline list-item", "OneTwo")]
#[case::flow("flow", "One Two")]
#[case::flow_root("flow-root", "One Two")]
#[case::list_item("list-item", "One Two")]
#[case::flow_root_list_item("flow-root list-item", "One Two")]
#[case::inline_flow_root("inline flow-root", "One Two")]
#[case::inline_flow_root_list_item("inline flow-root list-item", "One Two")]
#[case::flex("flex", "One Two")]
#[case::inline_flex("inline-flex", "One Two")]
#[case::webkit_flex("-webkit-flex", "One Two")]
#[case::grid("grid", "One Two")]
#[case::inline_grid("inline-grid", "One Two")]
#[case::grid_lanes("grid-lanes", "One Two")]
#[case::inline_grid_lanes("inline-grid-lanes", "One Two")]
#[case::table("table", "One Two")]
#[case::inline_table("inline-table", "One Two")]
#[case::table_caption("table-caption", "One Two")]
#[case::table_row("table-row", "One Two")]
#[case::ruby("ruby", "One Two")]
#[case::block_ruby("block ruby", "One Two")]
#[case::inline_ruby("inline ruby", "One Two")]
#[case::ruby_base("ruby-base", "One Two")]
#[case::ruby_text("ruby-text", "One Two")]
#[case::webkit_box("-webkit-box", "One Two")]
#[case::webkit_inline_box("-webkit-inline-box", "One Two")]
fn css_display_categories_control_text_separation(
    #[case] css: &str,
    #[case] expected: &str,
) -> TestResult<()> {
    let mut document = Document::new();
    let root = document.root_node_id();
    let button = push_element(&mut document, root, "button", &[]);
    push_text(&mut document, button, "One");
    let child = document.push_child(
        button,
        NodeEntry::element("span", Vec::new()).with_style(false, Display::from_css(css)),
    );
    push_text(&mut document, child, "Two");
    let tree = document.build_accessibility_tree();
    verify_that!(node(&tree, button).label(), some(eq(expected)))
        .with_failure_message(|| css.to_string())
}

#[test]
fn namespaced_id_does_not_satisfy_aria_id_references() -> TestResult<()> {
    let mut document = Document::new();
    let root = document.root_node_id();
    let button = push_element(
        &mut document,
        root,
        "button",
        &[("aria-labelledby", "target")],
    );
    push_text(&mut document, button, "Fallback");
    let namespaced = document.push_child(
        root,
        NodeEntry::element_with_namespaces(
            "span",
            vec![(
                "id".to_string(),
                Some("urn:example".to_string()),
                "target".to_string(),
            )],
        ),
    );
    push_text(&mut document, namespaced, "Wrong");

    let tree = document.build_accessibility_tree();
    verify_that!(
        tree.nodes,
        contains((
            eq(AccessKitNodeId(button.0)),
            matches_pattern!(AccessKitNode {
                label(): some(eq("Fallback")),
                *labelled_by(): is_empty(),
            })
        ))
    )
}

#[test]
fn empty_id_does_not_label_a_control() -> TestResult<()> {
    let mut document = Document::new();
    let root = document.root_node_id();
    let label = push_element(&mut document, root, "label", &[("for", "")]);
    push_text(&mut document, label, "Label");
    let input = push_element(&mut document, root, "input", &[("id", "")]);

    let tree = document.build_accessibility_tree();
    verify_that!(
        tree.nodes,
        contains((
            eq(AccessKitNodeId(input.0)),
            matches_pattern!(AccessKitNode {
                label(): none(),
                *labelled_by(): is_empty(),
            })
        ))
    )
}

#[test]
fn embedded_control_uses_its_live_value() -> TestResult<()> {
    let mut document = Document::new();
    let root = document.root_node_id();
    let button = push_element(
        &mut document,
        root,
        "button",
        &[("aria-labelledby", "label")],
    );
    let label = push_element(&mut document, root, "span", &[("id", "label")]);
    document.push_child(
        label,
        NodeEntry::element("input", Vec::new())
            .with_style(false, Display::ATOMIC_INLINE)
            .with_control_value(Some("changed".to_string())),
    );

    let tree = document.build_accessibility_tree();
    verify_that!(
        tree.nodes,
        contains((
            eq(AccessKitNodeId(button.0)),
            matches_pattern!(AccessKitNode {
                label(): some(eq("changed")),
            })
        ))
    )
}

#[test]
fn presentational_role_uses_generic_container_for_nonfocusable_heading() -> TestResult<()> {
    verify_that!(role("h1", &[("role", "none")]), eq(Role::GenericContainer))
}

#[test]
fn external_node_ids_are_preserved() -> TestResult<()> {
    let root_id = NodeId(7);
    let child_id = NodeId((3_u64 << 32) | 9);
    let mut document = Document::with_root_entry(root_id, NodeEntry::new(NodeData::Document));
    document.push_child_with_id(root_id, child_id, NodeEntry::element("button", Vec::new()));
    document.set_focus(Some(child_id));

    let tree = document.build_accessibility_tree();
    verify_that!(
        tree.nodes,
        all!(
            contains((eq(AccessKitNodeId(root_id.0)), anything())),
            contains((eq(AccessKitNodeId(child_id.0)), anything()))
        )
    )?;
    verify_that!(tree.focus, eq(AccessKitNodeId(child_id.0)))
}
