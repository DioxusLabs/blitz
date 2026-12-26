use accesskit::{Node as AccessKitNode, NodeId, Role, TreeUpdate};
use blitz_dom::{DocumentConfig, QualName, local_name, ns};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::shell::{ColorScheme, Viewport};
use rstest::rstest;
use std::sync::Arc;
use test_that::prelude::*;

#[test]
fn includes_aria_label_as_label() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html><div role="button" aria-label="A node"></div></html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                label(): some(eq("A node")),
            })
        ))
    )
}

#[test]
fn includes_aria_labelledby_as_labelled_by_for_one_node() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <div role="button" aria-labelledby="arbitrary-element"></div>
          <label id="arbitrary-element">Label</label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    let label_node_id = node_id_with_role(&tree_update, Role::Label)?;
    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                *labelled_by(): container_eq(vec![label_node_id]),
            })
        ))
    )
}

#[test]
fn includes_aria_labelledby_as_labelled_by_for_two_nodes() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <div role="button" aria-labelledby="arbitrary-element another-element"></div>
          <label id="another-element">Another label</label>
          <nav id="arbitrary-element">Label</nav>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    // The order of the IDs is the order of the IDs in the aria-labelledby attribute, which is
    // important to the assertion.
    let expected_node_ids = [
        node_id_with_role(&tree_update, Role::Navigation)?,
        node_id_with_role(&tree_update, Role::Label)?,
    ];
    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                *labelled_by(): container_eq(expected_node_ids),
            })
        ))
    )
}

#[test]
fn ignores_labelledby_element_which_does_not_correspond_to_element_in_the_dom() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html><div role="button" aria-labelledby="nonexistent-element"></div></html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                *labelled_by(): is_empty(),
            })
        ))
    )
}

#[test]
fn uses_text_of_aria_labelledby_targets_as_label() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <div role="button" aria-labelledby="second first"></div>
          <span id="first">  First </span>
          <span id="second">Second
            label</span>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                label(): some(eq("Second label First")),
            })
        ))
    )
}

#[test]
fn aria_labelledby_takes_precedence_over_aria_label_and_content() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <button aria-label="Ignored" aria-labelledby="label">Click</button>
          <span id="label">Save</span>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    let span_node_id = node_id_with_tag(&tree_update, "span")?;
    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                label(): some(eq("Save")),
                *labelled_by(): container_eq(vec![span_node_id]),
            })
        ))
    )
}

#[test]
fn includes_self_reference_and_nested_text_in_aria_labelledby() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <div role="button" id="self" aria-labelledby="self label">Delete</div>
          <span id="label">file<b>name</b></span>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    let button_node_id = node_id_with_role(&tree_update, Role::Button)?;
    let span_node_id = node_id_with_tag(&tree_update, "span")?;
    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                label(): some(eq("Delete filename")),
                *labelled_by(): container_eq(vec![button_node_id, span_node_id]),
            })
        ))
    )
}

#[test]
fn uses_aria_label_of_aria_labelledby_target() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <div role="button" aria-labelledby="label"></div>
          <span id="label" aria-label="From aria-label">From content</span>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                label(): some(eq("From aria-label")),
            })
        ))
    )
}

#[test]
fn uses_hidden_aria_labelledby_targets_for_label_without_referencing_them() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <div role="button" aria-labelledby="hidden-element hidden-descendant"></div>
          <span id="hidden-element" style="display: none">Save</span>
          <div style="visibility: hidden"><span id="hidden-descendant">file</span></div>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                label(): some(eq("Save file")),
                *labelled_by(): is_empty(),
            })
        ))
    )
}

#[test]
fn falls_back_to_aria_label_when_aria_labelledby_targets_have_no_text() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <div role="button" aria-label="Fallback" aria-labelledby="empty"></div>
          <span id="empty"></span>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                label(): some(eq("Fallback")),
            })
        ))
    )
}

#[test]
fn uses_img_alt_text_as_accessible_name() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <img alt="Image label">
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Image),
                label(): some(eq("Image label")),
            })
        ))
    )
}

#[test]
fn populates_labelled_by_from_label_element() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <button id="arbitrary-button"></button>
          <label for="arbitrary-button">Button label</label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    let label_node_id = node_id_with_role(&tree_update, Role::Label)?;
    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                *labelled_by(): container_eq([label_node_id]),
            })
        ))
    )
}

#[test]
fn populates_labelled_by_when_label_element_precedes_target() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <label for="arbitrary-button">Button label</label>
          <button id="arbitrary-button"></button>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    let label_node_id = node_id_with_role(&tree_update, Role::Label)?;
    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                *labelled_by(): container_eq([label_node_id]),
                label(): some(eq("Button label")),
            })
        ))
    )
}

#[test]
fn includes_all_label_elements_referencing_the_same_target_in_document_order() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <label for="arbitrary-button">First</label>
          <button id="arbitrary-button"></button>
          <label for="arbitrary-button">Second</label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    let first_label_id = label_node_id_with_value(&tree_update, "First")?;
    let second_label_id = label_node_id_with_value(&tree_update, "Second")?;
    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                *labelled_by(): container_eq([first_label_id, second_label_id]),
                label(): some(eq("First Second")),
            })
        ))
    )
}

#[test]
fn labels_each_target_with_its_own_label_element() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <button id="first-button"></button>
          <label for="first-button">First label</label>
          <button id="second-button"></button>
          <label for="second-button">Second label</label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        all!(
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Button),
                    label(): some(eq("First label")),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Button),
                    label(): some(eq("Second label")),
                })
            ))
        )
    )
}

#[test]
fn label_element_takes_precedence_over_content_of_target() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <button id="arbitrary-button">Content</button>
          <label for="arbitrary-button">Label</label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    let label_node_id = node_id_with_role(&tree_update, Role::Label)?;
    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                label(): some(eq("Label")),
                *labelled_by(): container_eq([label_node_id]),
            })
        ))
    )
}

#[test]
fn aria_labelledby_takes_precedence_over_label_element() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <button id="arbitrary-button" aria-labelledby="referenced"></button>
          <label for="arbitrary-button">Label element</label>
          <span id="referenced">Referenced</span>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    let span_node_id = node_id_with_tag(&tree_update, "span")?;
    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                label(): some(eq("Referenced")),
                *labelled_by(): container_eq([span_node_id]),
            })
        ))
    )
}

#[test]
fn aria_label_takes_precedence_over_label_element() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <button id="arbitrary-button" aria-label="Aria label"></button>
          <label for="arbitrary-button">Label element</label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                label(): some(eq("Aria label")),
                *labelled_by(): is_empty(),
            })
        ))
    )
}

#[test]
fn ignores_label_element_whose_for_does_not_match_any_element() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <button id="arbitrary-button"></button>
          <label for="nonexistent-element">Label</label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                *labelled_by(): is_empty(),
                label(): none(),
            })
        ))
    )
}

#[test]
fn ignores_label_element_without_for_attribute() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <button id="arbitrary-button"></button>
          <label>Label</label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                *labelled_by(): is_empty(),
                label(): none(),
            })
        ))
    )
}

#[test]
fn ignores_label_element_which_is_hidden() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <button id="arbitrary-button"></button>
          <label for="arbitrary-button" style="display: none;">Label</label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                *labelled_by(): is_empty(),
                label(): none(),
            })
        ))
    )
}

#[test]
fn ignores_label_element_whose_target_is_hidden() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <button id="arbitrary-button" style="display: none;"></button>
          <label for="arbitrary-button">Label</label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        all!(
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Label),
                })
            )),
            not(contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Button),
                })
            )))
        )
    )
}

#[test]
fn associates_label_element_with_first_element_having_the_referenced_id() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <button id="duplicate"></button>
          <nav id="duplicate" role="checkbox"></nav>
          <label for="duplicate">Label</label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        all!(
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Button),
                    label(): some(eq("Label")),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::CheckBox),
                    *labelled_by(): is_empty(),
                })
            ))
        )
    )
}

#[test]
fn blank_aria_label_does_not_take_precedence_over_label_element() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <button id="arbitrary-button" aria-label="   "></button>
          <label for="arbitrary-button">Label element</label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    let label_node_id = node_id_with_role(&tree_update, Role::Label)?;
    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                label(): some(eq("Label element")),
                *labelled_by(): container_eq([label_node_id]),
            })
        ))
    )
}

#[test]
fn aria_label_takes_precedence_over_img_alt() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html><img alt="Alt text" aria-label="Aria label"></html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Image),
                label(): some(eq("Aria label")),
            })
        ))
    )
}

#[test]
fn aria_labelledby_takes_precedence_over_img_alt() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <img alt="Alt text" aria-labelledby="referenced">
          <span id="referenced">Referenced</span>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    let span_node_id = node_id_with_tag(&tree_update, "span")?;
    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Image),
                label(): some(eq("Referenced")),
                *labelled_by(): container_eq([span_node_id]),
            })
        ))
    )
}

#[test]
fn img_without_alt_has_no_label() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(r#"<html><img></html>"#, default_document_config());
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Image),
                label(): none(),
                *labelled_by(): is_empty(),
            })
        ))
    )
}

#[test]
fn populates_label_of_text_input_textarea_and_select_from_label_element() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <label for="text-input">Input label</label>
          <input id="text-input">
          <label for="text-area">Textarea label</label>
          <textarea id="text-area"></textarea>
          <label for="select-box">Select label</label>
          <select id="select-box"><option>One</option></select>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        all!(
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::TextInput),
                    label(): some(eq("Input label")),
                    *labelled_by(): len(eq(1)),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::MultilineTextInput),
                    label(): some(eq("Textarea label")),
                    *labelled_by(): len(eq(1)),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::ComboBox),
                    label(): some(eq("Select label")),
                    *labelled_by(): len(eq(1)),
                })
            ))
        )
    )
}

#[test]
fn ignores_invalid_idrefs_among_valid_aria_labelledby_idrefs() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <div role="button" aria-labelledby="nonexistent-element first"></div>
          <span id="first">First</span>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    let span_node_id = node_id_with_tag(&tree_update, "span")?;
    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                label(): some(eq("First")),
                *labelled_by(): container_eq([span_node_id]),
            })
        ))
    )
}

#[test]
fn ignores_blank_aria_label() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <div role="button" aria-label=""></div>
          <div role="checkbox" aria-label="   "></div>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        all!(
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Button),
                    label(): none(),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::CheckBox),
                    label(): none(),
                })
            ))
        )
    )
}

#[test]
fn falls_back_to_img_alt_when_aria_label_is_blank() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html><img alt="Alt text" aria-label="  "></html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Image),
                label(): some(eq("Alt text")),
            })
        ))
    )
}

#[test]
fn ignores_empty_and_blank_img_alt() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html><img alt=""><img alt="   "></html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        labels_of_elements_with_tag(&tree_update, "img"),
        {none(), none()}
    )
}

#[test]
fn uses_figcaption_as_label_of_img_without_alt() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <figure>
            <img>
            <figcaption>Caption <b>text</b></figcaption>
          </figure>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Image),
                label(): some(eq("Caption text")),
            })
        ))
    )
}

#[test]
fn uses_figcaption_as_label_of_img_nested_in_figure_content() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <figure>
            <div><a href="arbitrary"><img></a></div>
            <figcaption>Caption</figcaption>
          </figure>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Image),
                label(): some(eq("Caption")),
            })
        ))
    )
}

#[test]
fn img_alt_takes_precedence_over_figcaption() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <figure>
            <img alt="Alt text">
            <figcaption>Caption</figcaption>
          </figure>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Image),
                label(): some(eq("Alt text")),
            })
        ))
    )
}

#[test]
fn does_not_use_figcaption_for_img_with_empty_alt() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <figure>
            <img alt="">
            <figcaption>Caption</figcaption>
          </figure>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("img")),
                label(): none(),
            })
        ))
    )
}

#[test]
fn does_not_use_figcaption_for_img_with_title() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <figure>
            <img title="Title text">
            <figcaption>Caption</figcaption>
          </figure>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("img")),
                label(): none(),
            })
        ))
    )
}

#[test]
fn does_not_use_figcaption_for_img_in_figure_with_other_content() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <figure>
            <img>
            <p>Other content</p>
            <figcaption>Caption</figcaption>
          </figure>
          <figure>
            <img>
            <img>
            <figcaption>Another caption</figcaption>
          </figure>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        labels_of_elements_with_tag(&tree_update, "img"),
        {none(), none(), none()}
    )
}

#[test]
fn does_not_use_figcaption_for_img_outside_figure_with_figcaption() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <img>
          <figure><figcaption>Caption</figcaption></figure>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Image),
                label(): none(),
            })
        ))
    )
}

#[test]
fn ignores_label_element_whose_target_is_not_labelable() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <div id="div-target" role="button"></div>
          <label for="div-target">Div label</label>
          <nav id="nav-target" role="checkbox"></nav>
          <label for="nav-target">Nav label</label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        all!(
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Button),
                    label(): none(),
                    *labelled_by(): is_empty(),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::CheckBox),
                    label(): none(),
                    *labelled_by(): is_empty(),
                })
            ))
        )
    )
}

#[test]
fn ignores_label_element_when_first_element_with_the_referenced_id_is_not_labelable()
-> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <div id="duplicate"></div>
          <button id="duplicate"></button>
          <label for="duplicate">Label</label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                label(): none(),
                *labelled_by(): is_empty(),
            })
        ))
    )
}

#[test]
fn populates_label_of_meter_output_progress_and_checkbox_from_label_element() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <label for="meter-target">Meter label</label>
          <meter id="meter-target"></meter>
          <label for="output-target">Output label</label>
          <output id="output-target"></output>
          <label for="progress-target">Progress label</label>
          <progress id="progress-target"></progress>
          <label for="checkbox-target">Checkbox label</label>
          <input id="checkbox-target" type="checkbox">
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        all!(
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Meter),
                    label(): some(eq("Meter label")),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Status),
                    label(): some(eq("Output label")),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::ProgressIndicator),
                    label(): some(eq("Progress label")),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::CheckBox),
                    label(): some(eq("Checkbox label")),
                })
            ))
        )
    )
}

#[test]
fn populates_label_from_label_element_wrapping_the_target() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html><label>Name <input></label></html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    let label_node_id = node_id_with_role(&tree_update, Role::Label)?;
    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::TextInput),
                label(): some(eq("Name")),
                *labelled_by(): container_eq([label_node_id]),
            })
        ))
    )
}

#[test]
fn excludes_wrapped_target_content_from_label_text() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <label>Notes <textarea>Draft</textarea> here</label>
          <label>Save <button>Go</button> now</label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        all!(
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::MultilineTextInput),
                    label(): some(eq("Notes here")),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Button),
                    label(): some(eq("Save now")),
                })
            ))
        )
    )
}

#[test]
fn wrapping_label_element_labels_only_its_first_labelable_descendant() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <label>
            <span>Label</span>
            <input>
            <textarea></textarea>
          </label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        all!(
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::TextInput),
                    label(): some(eq("Label")),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::MultilineTextInput),
                    label(): none(),
                    *labelled_by(): is_empty(),
                })
            ))
        )
    )
}

#[test]
fn for_attribute_takes_precedence_over_wrapped_target() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <label for="referenced">Label <input></label>
          <button id="referenced"></button>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        all!(
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Button),
                    label(): some(eq("Label")),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::TextInput),
                    label(): none(),
                    *labelled_by(): is_empty(),
                })
            ))
        )
    )
}

#[test]
fn does_not_label_wrapped_target_when_for_attribute_references_non_labelable_element()
-> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <label for="not-labelable">Label <input></label>
          <nav id="not-labelable"></nav>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::TextInput),
                label(): none(),
                *labelled_by(): is_empty(),
            })
        ))
    )
}

#[test]
fn combines_wrapping_and_for_label_elements_in_document_order() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <label>Outer <input id="target"></label>
          <label for="target">Second</label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    let outer_label_id = label_node_id_with_value(&tree_update, "Outer")?;
    let second_label_id = label_node_id_with_value(&tree_update, "Second")?;
    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::TextInput),
                label(): some(eq("Outer Second")),
                *labelled_by(): container_eq([outer_label_id, second_label_id]),
            })
        ))
    )
}

#[test]
fn aria_label_of_wrapped_target_takes_precedence_over_wrapping_label_element() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html><label>Label <input aria-label="Aria label"></label></html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::TextInput),
                label(): some(eq("Aria label")),
                *labelled_by(): is_empty(),
            })
        ))
    )
}

#[test]
fn uses_alt_of_image_input_as_label() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <input type="image" alt="Image button">
          <input type="image" alt="  ">
          <input type="text" alt="Ignored on other types">
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        labels_of_elements_with_tag(&tree_update, "input"),
        {some(eq("Image button")), none(), none()}
    )
}

#[test]
fn uses_value_of_button_inputs_as_label() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <input type="button" value="Click">
          <input type="submit" value="Send">
          <input type="reset" value="Clear">
          <input type="button">
          <input type="text" value="Not a label">
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        labels_of_elements_with_tag(&tree_update, "input"),
        {
            some(eq("Click")),
            some(eq("Send")),
            some(eq("Clear")),
            none(),
            none()
        }
    )
}

#[test]
fn label_element_and_aria_label_take_precedence_over_input_value_and_alt() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <input id="button-input" type="button" value="Value">
          <label for="button-input">Label element</label>
          <input id="image-input" type="image" alt="Alt" aria-label="Aria label">
          <label for="image-input">Ignored label element</label>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        labels_of_elements_with_tag(&tree_update, "input"),
        {some(eq("Label element")), some(eq("Aria label"))}
    )
}

#[test]
fn uses_first_legend_child_as_label_of_fieldset() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <fieldset>
            <div><legend>Nested legend</legend></div>
            <legend>Group <b>name</b></legend>
            <legend>Second legend</legend>
          </fieldset>
          <fieldset><div>No legend</div></fieldset>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        labels_of_elements_with_tag(&tree_update, "fieldset"),
        {some(eq("Group name")), none()}
    )
}

#[test]
fn uses_first_caption_child_as_label_of_table() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <table>
            <caption>Sales <i>figures</i></caption>
            <tr><td>1</td></tr>
          </table>
          <table><tr><td>No caption</td></tr></table>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        labels_of_elements_with_tag(&tree_update, "table"),
        {some(eq("Sales figures")), none()}
    )
}

#[test]
fn uses_subtree_of_first_summary_child_of_details_as_label() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <details open>
            <summary>More <i>info</i></summary>
            <summary>Second summary</summary>
            Details content
          </details>
          <div><summary>Not in details</summary></div>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        labels_of_elements_with_tag(&tree_update, "summary"),
        {some(eq("More info")), none(), none()}
    )
}

#[test]
fn provides_text_of_label_element_as_value() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <label for="arbitrary-button">  Save <span>the   file</span> </label>
          <button id="arbitrary-button"></button>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Label),
                value(): some(eq("Save the file")),
            })
        ))
    )
}

#[test]
fn excludes_wrapped_control_from_value_of_label_element() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html><label>Notes <textarea>Draft</textarea> here</label></html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Label),
                value(): some(eq("Notes here")),
            })
        ))
    )
}

#[test]
fn provides_text_of_legend_element_as_value() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html><fieldset><legend>Group <b>name</b></legend></fieldset></html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Label),
                value(): some(eq("Group name")),
            })
        ))
    )
}

#[test]
fn omits_value_of_label_element_without_text() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html><label for="arbitrary-button"></label><button id="arbitrary-button"></button></html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Label),
                value(): none(),
            })
        ))
    )
}

#[test]
fn uses_content_as_label_of_elements_named_from_content() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <button>Click <b>me</b></button>
          <a href="arbitrary">Link text</a>
          <h1>Heading text</h1>
          <div role="tab">Tab text</div>
          <div role="menuitem">Item text</div>
          <div role="gridcell">Cell text</div>
          <div role="columnheader">Column text</div>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        all!(
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Button),
                    label(): some(eq("Click me")),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Link),
                    label(): some(eq("Link text")),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Heading),
                    label(): some(eq("Heading text")),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Tab),
                    label(): some(eq("Tab text")),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::MenuItem),
                    label(): some(eq("Item text")),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::GridCell),
                    label(): some(eq("Cell text")),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::ColumnHeader),
                    label(): some(eq("Column text")),
                })
            ))
        )
    )
}

#[test]
fn aria_label_takes_precedence_over_content() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <button aria-label="Aria label">Content</button>
          <a href="arbitrary" aria-label="  ">Blank aria-label</a>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        all!(
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Button),
                    label(): some(eq("Aria label")),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Link),
                    label(): some(eq("Blank aria-label")),
                })
            ))
        )
    )
}

#[test]
fn does_not_use_content_as_label_of_elements_not_named_from_content() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <p>Paragraph text</p>
          <span>Span text</span>
          <div>Div text</div>
          <table><tr><th>Header text</th><td>Cell text</td></tr></table>
          <button></button>
        </html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        each(
            (
                anything(),
                matches_pattern!(AccessKitNode { label(): none() })
            )
                .or((
                    anything(),
                    matches_pattern!(AccessKitNode { role(): eq(Role::TextRun) })
                ))
        )
    )
}

#[test]
fn does_not_populate_labelled_by_from_text_content() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html><p>Paragraph text</p><button>Click</button><h1>Heading</h1></html>"#,
        default_document_config(),
    );
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        each((
            anything(),
            matches_pattern!(AccessKitNode { *labelled_by(): is_empty() })
        ))
    )
}

#[test]
fn aria_labelledby_references_first_element_in_tree_order_with_duplicate_id() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <div role="button" aria-labelledby="duplicate"></div>
          <span id="first">First</span>
          <span id="second">Second</span>
        </html>"#,
        default_document_config(),
    );
    assign_duplicate_id_in_reverse_tree_order(&mut document, "duplicate", "#first", "#second");
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                label(): some(eq("First")),
            })
        ))
    )
}

#[test]
fn label_element_labels_first_element_in_tree_order_with_duplicate_id() -> TestResult<()> {
    let mut document = HtmlDocument::from_html(
        r#"<html>
          <label for="duplicate">Label</label>
          <button id="first"></button>
          <textarea id="second"></textarea>
        </html>"#,
        default_document_config(),
    );
    assign_duplicate_id_in_reverse_tree_order(&mut document, "duplicate", "#first", "#second");
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        all!(
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::Button),
                    label(): some(eq("Label")),
                })
            )),
            contains((
                anything(),
                matches_pattern!(AccessKitNode {
                    role(): eq(Role::MultilineTextInput),
                    label(): none(),
                    *labelled_by(): is_empty(),
                })
            ))
        )
    )
}

#[rstest]
#[case::includes_aria_label_as_label(
    r#"<html><div role="button" aria-label="A node"></div></html>"#,
    "A node"
)]
#[case::uses_text_of_aria_labelledby_targets_as_label(
    r#"<html>
          <div role="button" aria-labelledby="second first"></div>
          <span id="first">  First </span>
          <span id="second">Second
            label</span>
        </html>"#,
    "Second label First"
)]
#[case::uses_aria_label_of_aria_labelledby_target(
    r#"<html>
          <div role="button" aria-labelledby="label"></div>
          <span id="label" aria-label="From aria-label">From content</span>
        </html>"#,
    "From aria-label"
)]
#[case::falls_back_to_aria_label_when_aria_labelledby_targets_have_no_text(
    r#"<html>
          <div role="button" aria-label="Fallback" aria-labelledby="empty"></div>
          <span id="empty"></span>
        </html>"#,
    "Fallback"
)]
#[case::uses_text_of_label_element_as_label_of_target(
    r#"<html>
          <button id="arbitrary-button"></button>
          <label for="arbitrary-button">  Button   label </label>
        </html>"#,
    "Button label"
)]
#[case::uses_text_of_nested_elements_in_label_element(
    r#"<html>
          <button id="arbitrary-button"></button>
          <label for="arbitrary-button">Save <span>the file</span> now</label>
        </html>"#,
    "Save the file now"
)]
#[case::does_not_follow_aria_labelledby_of_aria_labelledby_target(
    r#"<html>
          <div role="button" aria-labelledby="first"></div>
          <span id="first" aria-labelledby="second">First</span>
          <span id="second">Second</span>
        </html>"#,
    "First"
)]
#[case::uses_text_of_aria_hidden_aria_labelledby_target_as_label(
    r#"<html>
          <div role="button" aria-labelledby="hidden-element"></div>
          <span id="hidden-element" aria-hidden="true">Save</span>
        </html>"#,
    "Save"
)]
#[case::includes_img_alt_in_label_element_text(
    r#"<html>
          <button id="arbitrary-button"></button>
          <label for="arbitrary-button">Save <img alt="the file"> now</label>
        </html>"#,
    "Save the file now"
)]
#[case::includes_img_alt_in_aria_labelledby_target_text(
    r#"<html>
          <div role="button" aria-labelledby="nested-img direct-img"></div>
          <span id="nested-img">Save <img alt="logo"></span>
          <img id="direct-img" alt="now" aria-label="">
        </html>"#,
    "Save logo now"
)]
#[case::prefers_img_aria_label_over_alt_in_label_element_text(
    r#"<html>
          <button id="arbitrary-button"></button>
          <label for="arbitrary-button"><img alt="Alt text" aria-label="Aria label"></label>
        </html>"#,
    "Aria label"
)]
#[case::concatenates_elements_with_space_between_them_when_markup_does_not_include_whitespace(
    "<html><button><div>Node</div><div>content</div></button></html>",
    "Node content"
)]
#[case::separates_text_from_following_block_element_within_inline_parent(
    r#"<html><div role="button" aria-labelledby="target"></div><span id="target">Save<div>file</div></span></html>"#,
    "Save file"
)]
#[case::does_not_separate_adjacent_inline_content_in_block_parent(
    "<html><button>Sa<b>ve</b></button></html>",
    "Save"
)]
#[case::does_not_separate_text_around_comment(
    "<html><button>Sa<!-- arbitrary comment -->ve</button></html>",
    "Save"
)]
#[case::does_not_separate_text_around_display_none_element(
    r#"<html><button>Sa<span style="display: none">arbitrary</span>ve</button></html>"#,
    "Save"
)]
#[case::does_not_separate_text_around_display_contents_inline_element(
    r#"<html><button>Sa<span style="display: contents">v</span>e</button></html>"#,
    "Save"
)]
#[case::separates_table_cells(
    "<html><button><table><tr><td>First</td><td>second</td></tr></table></button></html>",
    "First second"
)]
#[case::separates_elements_with_display_table_cell(
    r#"<html><button><span style="display: table-cell">First</span><span style="display: table-cell">second</span></button></html>"#,
    "First second"
)]
#[case::separates_floated_element_from_surrounding_text(
    r#"<html><button><span style="float: left">First</span>second</button></html>"#,
    "First second"
)]
#[case::separates_absolutely_positioned_element_from_surrounding_text(
    r#"<html><button><span style="position: absolute">First</span>second</button></html>"#,
    "First second"
)]
#[case::separates_img_alt_from_adjacent_text(
    r#"<html><button>Save<img alt="the">file</button></html>"#,
    "Save the file"
)]
#[case::separates_embedded_input_value_from_adjacent_text(
    r#"<html><button>Flash<input value="5">times</button></html>"#,
    "Flash 5 times"
)]
#[case::separates_inline_block_element_from_adjacent_text(
    r#"<html><button>Save<span style="display: inline-block">the</span>file</button></html>"#,
    "Save the file"
)]
#[case::does_not_separate_text_around_inline_element_containing_only_aria_hidden_block(
    r#"<html><button>Sa<span><div aria-hidden="true">arbitrary</div></span>ve</button></html>"#,
    "Save"
)]
#[case::separates_text_around_line_break(
    "<html><button>First<br>second</button></html>",
    "First second"
)]
#[case::does_not_separate_text_around_hidden_line_break(
    r#"<html><button>First<br style="display: none;">second</button></html>"#,
    "Firstsecond"
)]
#[case::separates_block_before_pseudo_element_from_content(
    r#"<html>
          <style>.arbitrary::before { content: "First"; display: block; }</style>
          <button><div class="arbitrary">second</div></button>
        </html>"#,
    "First second"
)]
#[case::separates_block_after_pseudo_element_from_content(
    r#"<html>
          <style>.arbitrary::after { content: "second"; display: block; }</style>
          <button><div class="arbitrary">First</div></button>
        </html>"#,
    "First second"
)]
#[case::separates_inline_block_pseudo_element_from_content(
    r#"<html>
          <style>.arbitrary::before { content: "First"; display: inline-block; }</style>
          <button><span class="arbitrary">second</span></button>
        </html>"#,
    "First second"
)]
#[case::joins_inline_pseudo_elements_to_content_without_space(
    r#"<html>
          <style>
            .arbitrary::before { content: "Sa"; }
            .arbitrary::after { content: "e"; }
          </style>
          <button><span class="arbitrary">v</span></button>
        </html>"#,
    "Save"
)]
#[case::excludes_hidden_descendants_of_visible_aria_labelledby_target(
    r#"<html>
          <div role="button" aria-labelledby="target"></div>
          <span id="target">Save
            <span style="display: none">secret</span>
            <span aria-hidden="true">hidden</span>
            <span style="visibility: hidden">invisible</span>
            file</span>
        </html>"#,
    "Save file"
)]
#[case::excludes_hidden_descendants_of_label_element(
    r#"<html>
          <button id="arbitrary-button"></button>
          <label for="arbitrary-button">Save <span style="display: none">secret</span> file</label>
        </html>"#,
    "Save file"
)]
#[case::includes_hidden_descendants_of_hidden_aria_labelledby_target(
    r#"<html>
          <div role="button" aria-labelledby="target"></div>
          <div id="target" style="visibility: hidden">Save
            <span style="display: none">file</span></div>
        </html>"#,
    "Save file"
)]
#[case::uses_aria_label_of_descendants_of_aria_labelledby_target(
    r#"<html>
          <div role="button" aria-labelledby="target"></div>
          <span id="target">Save <span aria-label="the file">ignored</span> now
            <b aria-label="  ">blank aria-label is ignored</b></span>
        </html>"#,
    "Save the file now blank aria-label is ignored"
)]
#[case::uses_aria_label_of_descendants_of_label_element(
    r#"<html>
          <button id="arbitrary-button"></button>
          <label for="arbitrary-button">Save <span aria-label="the file">ignored</span></label>
        </html>"#,
    "Save the file"
)]
#[case::uses_value_of_embedded_text_inputs(
    r#"<html>
          <div role="button" aria-labelledby="target"></div>
          <span id="target">Flash <input value="5"> times and
            <textarea>notes</textarea> then <input type="password" value="secret"> done</span>
        </html>"#,
    "Flash 5 times and notes then done"
)]
#[case::uses_value_of_directly_referenced_text_input(
    r#"<html>
          <div role="button" aria-labelledby="referenced"></div>
          <input id="referenced" value="Entered" aria-label="Ignored">
        </html>"#,
    "Entered"
)]
#[case::uses_value_of_embedded_text_input_in_label_element_for_other_target(
    r#"<html>
          <label for="target">Flash <input value="5"> times</label>
          <button id="target"></button>
        </html>"#,
    "Flash 5 times"
)]
#[case::uses_value_of_embedded_range_controls(
    r#"<html>
          <div role="button" aria-labelledby="target"></div>
          <span id="target">
            <div role="slider" aria-valuenow="3" aria-valuetext="three"></div>
            <div role="spinbutton" aria-valuenow="4" aria-valuemin="0"></div>
            <input type="range" value="7">
          </span>
        </html>"#,
    "three 4 7"
)]
#[case::uses_chosen_option_of_embedded_select(
    r#"<html>
          <div role="button" aria-labelledby="target"></div>
          <span id="target">
            Send
            <select><option>One</option><option selected>Two</option></select>
            and
            <select><option>Three</option><option>Four</option></select>
          </span>
        </html>"#,
    "Send Two and Three"
)]
#[case::includes_generated_content_of_aria_labelledby_target_and_descendants(
    r#"<html>
          <head><style>
            #target::before { content: "Before-"; }
            #target::after { content: "-after"; }
            #inner::before { content: "["; }
            #inner::after { content: "]"; }
          </style></head>
          <body>
            <div role="button" aria-labelledby="target"></div>
            <span id="target">text <span id="inner">inner</span></span>
          </body>
        </html>"#,
    "Before-text [inner]-after"
)]
#[case::includes_img_alt_in_label_from_content(
    r#"<html><button><img alt="Save"> Draft</button></html>"#,
    "Save Draft"
)]
#[case::excludes_hidden_descendants_from_label_from_content(
    r#"<html>
          <button>Visible <span style="display: none">secret</span> <span aria-hidden="true">hidden</span>text</button>
        </html>"#,
    "Visible text"
)]
#[case::separates_chosen_options_of_embedded_multiple_select(
    r#"<html>
          <div role="button" aria-labelledby="target"></div>
          <span id="target">Pick
            <select multiple>
              <option selected>One</option>
              <option>Two</option>
              <option selected>Three</option>
            </select>
            now</span>
        </html>"#,
    "Pick One Three now"
)]
#[case::separates_selected_options_of_embedded_listbox(
    r#"<html>
          <div role="button" aria-labelledby="target"></div>
          <span id="target">Pick
            <div role="listbox">
              <div role="option" aria-selected="true">One</div>
              <div role="option" aria-selected="false">Two</div>
              <div role="option" aria-selected="true">Three</div>
            </div>
            now</span>
        </html>"#,
    "Pick One Three now"
)]
fn button_has_label(#[case] html: &str, #[case] expected_label: &str) -> TestResult<()> {
    let mut document = HtmlDocument::from_html(html, default_document_config());
    document.resolve_at_time_origin();

    let tree_update = document.build_accessibility_tree();

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                label(): some(eq(expected_label)),
            })
        ))
    )
}

#[rstest]
#[case::text("text")]
#[case::search("search")]
#[case::tel("tel")]
#[case::url("url")]
#[case::email("email")]
#[case::password("password")]
#[case::number("number")]
#[case::unknown_type("arbitrary-unknown-type")]
fn uses_native_placeholder_as_name_of_input_of_type_which_supports_it(
    #[case] input_type: &str,
) -> TestResult<()> {
    let tree_update = tree_of(&format!(
        r#"<html><input type="{input_type}" placeholder="Arbitrary placeholder"></html>"#
    ));

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("input")),
                label(): some(eq("Arbitrary placeholder")),
            })
        ))
    )
}

#[rstest]
#[case::text("text")]
#[case::search("search")]
#[case::tel("tel")]
#[case::url("url")]
#[case::email("email")]
#[case::password("password")]
#[case::number("number")]
fn uses_aria_placeholder_as_name_of_input_of_type_which_supports_it(
    #[case] input_type: &str,
) -> TestResult<()> {
    let tree_update = tree_of(&format!(
        r#"<html><input type="{input_type}" aria-placeholder="Arbitrary placeholder"></html>"#
    ));

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("input")),
                label(): some(eq("Arbitrary placeholder")),
            })
        ))
    )
}

#[rstest]
#[case::native_placeholder(
    r#"<html><textarea placeholder="Arbitrary placeholder"></textarea></html>"#
)]
#[case::aria_placeholder(
    r#"<html><textarea aria-placeholder="Arbitrary placeholder"></textarea></html>"#
)]
fn uses_placeholder_as_name_of_textarea(#[case] html: &str) -> TestResult<()> {
    let tree_update = tree_of(html);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("textarea")),
                label(): some(eq("Arbitrary placeholder")),
            })
        ))
    )
}

#[test]
fn uses_native_placeholder_as_name_in_preference_to_aria_placeholder() -> TestResult<()> {
    let tree_update = tree_of(
        r#"<html><input placeholder="Native placeholder" aria-placeholder="Aria placeholder"></html>"#,
    );

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("input")),
                label(): some(eq("Native placeholder")),
            })
        ))
    )
}

#[rstest]
#[case::empty_native_placeholder(
    r#"<html><input placeholder="" aria-placeholder="Aria placeholder"></html>"#
)]
#[case::blank_native_placeholder(
    r#"<html><input placeholder="   " aria-placeholder="Aria placeholder"></html>"#
)]
fn uses_aria_placeholder_as_name_when_native_placeholder_is_blank(
    #[case] html: &str,
) -> TestResult<()> {
    let tree_update = tree_of(html);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("input")),
                label(): some(eq("Aria placeholder")),
            })
        ))
    )
}

#[rstest]
#[case::no_placeholder(r#"<html><input></html>"#)]
#[case::empty_placeholders(r#"<html><input placeholder="" aria-placeholder=""></html>"#)]
#[case::blank_placeholders(r#"<html><input placeholder="  " aria-placeholder="&#9;"></html>"#)]
#[case::blank_native_placeholder(r#"<html><input placeholder="  "></html>"#)]
#[case::blank_aria_placeholder(r#"<html><input aria-placeholder="  "></html>"#)]
fn has_no_name_when_there_is_no_usable_placeholder(#[case] html: &str) -> TestResult<()> {
    let tree_update = tree_of(html);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("input")),
                label(): none(),
            })
        ))
    )
}

#[rstest]
#[case::native_with_spaces(
    r#"<html><input placeholder="  Arbitrary   placeholder  "></html>"#,
    "input",
    "Arbitrary placeholder"
)]
#[case::aria_with_spaces(
    r#"<html><input aria-placeholder="  Arbitrary   placeholder  "></html>"#,
    "input",
    "Arbitrary placeholder"
)]
#[case::native_with_tab(
    r#"<html><input placeholder="Arbitrary&#9;placeholder"></html>"#,
    "input",
    "Arbitrary placeholder"
)]
#[case::textarea_with_line_break(
    r#"<html><textarea placeholder="First line&#10;Second line"></textarea></html>"#,
    "textarea",
    "First line Second line"
)]
fn normalizes_the_name_taken_from_the_placeholder(
    #[case] html: &str,
    #[case] html_tag: &str,
    #[case] expected: &str,
) -> TestResult<()> {
    let tree_update = tree_of(html);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq(html_tag)),
                label(): some(eq(expected)),
            })
        ))
    )
}

#[rstest]
#[case::aria_labelledby(
    r#"<html><span id="arbitrary-element">Labelled by</span><input aria-labelledby="arbitrary-element" placeholder="Arbitrary placeholder"></html>"#,
    "Labelled by"
)]
#[case::aria_label(
    r#"<html><input aria-label="Aria label" placeholder="Arbitrary placeholder"></html>"#,
    "Aria label"
)]
#[case::label_element(
    r#"<html><label for="arbitrary-input">Label element</label><input id="arbitrary-input" placeholder="Arbitrary placeholder"></html>"#,
    "Label element"
)]
#[case::aria_label_over_label_element(
    r#"<html><label for="arbitrary-input">Label element</label><input id="arbitrary-input" aria-label="Aria label" placeholder="Arbitrary placeholder"></html>"#,
    "Aria label"
)]
#[case::aria_placeholder_below_label_element(
    r#"<html><label for="arbitrary-input">Label element</label><input id="arbitrary-input" aria-placeholder="Arbitrary placeholder"></html>"#,
    "Label element"
)]
fn prefers_other_name_sources_to_the_placeholder(
    #[case] html: &str,
    #[case] expected: &str,
) -> TestResult<()> {
    let tree_update = tree_of(html);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("input")),
                label(): some(eq(expected)),
            })
        ))
    )
}

#[test]
fn keeps_the_placeholder_property_when_another_name_source_wins() -> TestResult<()> {
    let tree_update = tree_of(
        r#"<html><input aria-label="Aria label" placeholder="Arbitrary placeholder"></html>"#,
    );

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("input")),
                placeholder(): some(eq("Arbitrary placeholder")),
            })
        ))
    )
}

#[rstest]
#[case::blank_aria_label(
    r#"<html><input aria-label="   " placeholder="Arbitrary placeholder"></html>"#
)]
#[case::aria_labelledby_without_matching_element(
    r#"<html><input aria-labelledby="missing-element" placeholder="Arbitrary placeholder"></html>"#
)]
#[case::aria_labelledby_with_blank_element(
    r#"<html><span id="blank-element">   </span><input aria-labelledby="blank-element" placeholder="Arbitrary placeholder"></html>"#
)]
#[case::label_element_without_text(
    r#"<html><label for="arbitrary-input">   </label><input id="arbitrary-input" placeholder="Arbitrary placeholder"></html>"#
)]
fn falls_back_to_the_placeholder_when_other_name_source_is_empty(
    #[case] html: &str,
) -> TestResult<()> {
    let tree_update = tree_of(html);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("input")),
                label(): some(eq("Arbitrary placeholder")),
            })
        ))
    )
}

#[test]
fn does_not_use_placeholder_as_name_when_title_provides_the_name() -> TestResult<()> {
    let tree_update = tree_of(
        r#"<html><input title="Arbitrary title" placeholder="Arbitrary placeholder"></html>"#,
    );

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("input")),
                label(): none(),
                tooltip(): some(eq("Arbitrary title")),
                description(): none(),
                placeholder(): some(eq("Arbitrary placeholder")),
            })
        ))
    )
}

#[rstest]
#[case::checkbox("checkbox")]
#[case::radio("radio")]
#[case::range("range")]
#[case::color("color")]
#[case::date("date")]
#[case::datetime_local("datetime-local")]
#[case::time("time")]
#[case::month("month")]
#[case::week("week")]
#[case::image("image")]
#[case::button("button")]
#[case::submit("submit")]
#[case::reset("reset")]
fn does_not_use_placeholder_as_name_of_input_of_type_which_does_not_support_it(
    #[case] input_type: &str,
) -> TestResult<()> {
    let tree_update = tree_of(&format!(
        r#"<html><input type="{input_type}" placeholder="Arbitrary placeholder" aria-placeholder="Arbitrary placeholder"></html>"#
    ));

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("input")),
                label(): none(),
            })
        ))
    )
}

// With the feature `file-input`, the document creates a button and a label inside a file input,
// and the name of the input is computed from their text. Without it, there is no name. Building
// the whole workspace enables the feature, but building only this crate does not, so the test
// only checks that the placeholder is not the name.
#[test]
fn does_not_use_placeholder_as_name_of_file_input() -> TestResult<()> {
    let tree_update = tree_of(
        r#"<html><input type="file" placeholder="Arbitrary placeholder" aria-placeholder="Arbitrary placeholder"></html>"#,
    );

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("input")),
                label(): not(some(eq("Arbitrary placeholder"))),
            })
        ))
    )
}

#[rstest]
#[case::div(
    r#"<html><div placeholder="Arbitrary placeholder"></div></html>"#,
    "div"
)]
#[case::textbox_on_div(
    r#"<html><div role="textbox" placeholder="Arbitrary placeholder"></div></html>"#,
    "div"
)]
#[case::searchbox_on_span(
    r#"<html><span role="searchbox" placeholder="Arbitrary placeholder"></span></html>"#,
    "span"
)]
#[case::button(
    r#"<html><button placeholder="Arbitrary placeholder"></button></html>"#,
    "button"
)]
#[case::select(
    r#"<html><select placeholder="Arbitrary placeholder"><option>One</option></select></html>"#,
    "select"
)]
fn does_not_use_placeholder_as_name_of_element_which_does_not_support_it(
    #[case] html: &str,
    #[case] html_tag: &str,
) -> TestResult<()> {
    let tree_update = tree_of(html);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq(html_tag)),
                label(): none(),
            })
        ))
    )
}

#[test]
fn uses_placeholder_as_name_of_input_whatever_its_role() -> TestResult<()> {
    let tree_update =
        tree_of(r#"<html><input role="button" placeholder="Arbitrary placeholder"></html>"#);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                role(): eq(Role::Button),
                label(): some(eq("Arbitrary placeholder")),
            })
        ))
    )
}

#[test]
fn uses_placeholder_as_name_when_title_is_blank() -> TestResult<()> {
    let tree_update =
        tree_of(r#"<html><input title="   " placeholder="Arbitrary placeholder"></html>"#);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("input")),
                label(): some(eq("Arbitrary placeholder")),
                tooltip(): none(),
            })
        ))
    )
}

#[rstest]
#[case::text_input(r#"<html><input title="Arbitrary title"></html>"#, "input")]
#[case::textarea(
    r#"<html><textarea title="Arbitrary title"></textarea></html>"#,
    "textarea"
)]
#[case::select(
    r#"<html><select title="Arbitrary title"><option>One</option></select></html>"#,
    "select"
)]
#[case::checkbox_input(
    r#"<html><input type="checkbox" title="Arbitrary title"></html>"#,
    "input"
)]
#[case::radio_input(
    r#"<html><input type="radio" title="Arbitrary title"></html>"#,
    "input"
)]
#[case::button_input(
    r#"<html><input type="button" title="Arbitrary title"></html>"#,
    "input"
)]
#[case::image_input(
    r#"<html><input type="image" title="Arbitrary title"></html>"#,
    "input"
)]
#[case::input_with_overridden_role(
    r#"<html><input role="button" title="Arbitrary title"></html>"#,
    "input"
)]
#[case::button_without_content(
    r#"<html><button title="Arbitrary title"></button></html>"#,
    "button"
)]
#[case::link_without_content(r##"<html><a href="#" title="Arbitrary title"></a></html>"##, "a")]
#[case::heading_without_content(r#"<html><h1 title="Arbitrary title"></h1></html>"#, "h1")]
#[case::img_without_alt(r#"<html><img title="Arbitrary title"></html>"#, "img")]
#[case::iframe(r#"<html><iframe title="Arbitrary title"></iframe></html>"#, "iframe")]
#[case::fieldset_without_legend(
    r#"<html><fieldset title="Arbitrary title"></fieldset></html>"#,
    "fieldset"
)]
#[case::table_without_caption(
    r#"<html><table title="Arbitrary title"><tr><td>Cell</td></tr></table></html>"#,
    "table"
)]
#[case::summary_without_content(
    r#"<html><details><summary title="Arbitrary title"></summary></details></html>"#,
    "summary"
)]
#[case::figure(
    r#"<html><figure title="Arbitrary title"><p>Content</p></figure></html>"#,
    "figure"
)]
#[case::navigation(
    r##"<html><nav title="Arbitrary title"><a href="#">Link</a></nav></html>"##,
    "nav"
)]
#[case::section(
    r#"<html><section title="Arbitrary title"><p>Content</p></section></html>"#,
    "section"
)]
#[case::button_role_without_content(
    r#"<html><div role="button" title="Arbitrary title"></div></html>"#,
    "div"
)]
#[case::textbox_role(
    r#"<html><div role="textbox" title="Arbitrary title"></div></html>"#,
    "div"
)]
fn uses_title_as_tooltip_of_element_without_other_name(
    #[case] html: &str,
    #[case] html_tag: &str,
) -> TestResult<()> {
    let tree_update = tree_of(html);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq(html_tag)),
                label(): none(),
                tooltip(): some(eq("Arbitrary title")),
                description(): none(),
            })
        ))
    )
}

#[rstest]
#[case::cell(
    r#"<html><table><tr><td title="Arbitrary title">Cell</td></tr></table></html>"#,
    "td"
)]
#[case::header_cell(
    r#"<html><table><tr><th title="Arbitrary title">Header</th></tr></table></html>"#,
    "th"
)]
#[case::row(
    r#"<html><table><tr title="Arbitrary title"><td>Cell</td></tr></table></html>"#,
    "tr"
)]
fn uses_title_as_tooltip_of_table_element_named_from_title_only(
    #[case] html: &str,
    #[case] html_tag: &str,
) -> TestResult<()> {
    let tree_update = tree_of(html);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq(html_tag)),
                label(): none(),
                tooltip(): some(eq("Arbitrary title")),
                description(): none(),
            })
        ))
    )
}

#[rstest]
#[case::aria_label(
    r#"<html><input aria-label="Aria label" title="Arbitrary title"></html>"#,
    "input",
    "Aria label"
)]
#[case::aria_labelledby(
    r#"<html><span id="arbitrary-element">Labelled by</span><input aria-labelledby="arbitrary-element" title="Arbitrary title"></html>"#,
    "input",
    "Labelled by"
)]
#[case::label_element(
    r#"<html><label for="arbitrary-input">Label element</label><input id="arbitrary-input" title="Arbitrary title"></html>"#,
    "input",
    "Label element"
)]
#[case::button_content(
    r#"<html><button title="Arbitrary title">Save</button></html>"#,
    "button",
    "Save"
)]
#[case::link_content(
    r##"<html><a href="#" title="Arbitrary title">Home</a></html>"##,
    "a",
    "Home"
)]
#[case::heading_content(
    r#"<html><h1 title="Arbitrary title">Heading</h1></html>"#,
    "h1",
    "Heading"
)]
#[case::summary_content(
    r#"<html><details><summary title="Arbitrary title">Summary</summary></details></html>"#,
    "summary",
    "Summary"
)]
#[case::img_alt(
    r#"<html><img alt="Alt text" title="Arbitrary title"></html>"#,
    "img",
    "Alt text"
)]
#[case::image_input_alt(
    r#"<html><input type="image" alt="Alt text" title="Arbitrary title"></html>"#,
    "input",
    "Alt text"
)]
#[case::button_input_value(
    r#"<html><input type="button" value="Go" title="Arbitrary title"></html>"#,
    "input",
    "Go"
)]
#[case::fieldset_legend(
    r#"<html><fieldset title="Arbitrary title"><legend>Legend</legend></fieldset></html>"#,
    "fieldset",
    "Legend"
)]
#[case::table_caption(
    r#"<html><table title="Arbitrary title"><caption>Caption</caption><tr><td>Cell</td></tr></table></html>"#,
    "table",
    "Caption"
)]
#[case::button_role_content(
    r#"<html><div role="button" title="Arbitrary title">Press</div></html>"#,
    "div",
    "Press"
)]
fn does_not_use_title_as_tooltip_when_other_source_provides_the_name(
    #[case] html: &str,
    #[case] html_tag: &str,
    #[case] expected_label: &str,
) -> TestResult<()> {
    let tree_update = tree_of(html);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq(html_tag)),
                label(): some(eq(expected_label)),
                tooltip(): none(),
                description(): some(eq("Arbitrary title")),
            })
        ))
    )
}

#[rstest]
#[case::blank_aria_label(r#"<html><input aria-label="   " title="Arbitrary title"></html>"#)]
#[case::aria_labelledby_without_matching_element(
    r#"<html><input aria-labelledby="missing-element" title="Arbitrary title"></html>"#
)]
#[case::aria_labelledby_with_blank_element(
    r#"<html><span id="blank-element">   </span><input aria-labelledby="blank-element" title="Arbitrary title"></html>"#
)]
#[case::label_element_without_text(
    r#"<html><label for="arbitrary-input">   </label><input id="arbitrary-input" title="Arbitrary title"></html>"#
)]
#[case::button_input_with_blank_value(
    r#"<html><input type="button" value="   " title="Arbitrary title"></html>"#
)]
fn uses_title_as_tooltip_when_other_name_source_is_empty(#[case] html: &str) -> TestResult<()> {
    let tree_update = tree_of(html);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("input")),
                label(): none(),
                tooltip(): some(eq("Arbitrary title")),
            })
        ))
    )
}

#[rstest]
#[case::div(r#"<html><div title="Arbitrary title">Text</div></html>"#, "div")]
#[case::span(r#"<html><span title="Arbitrary title">Text</span></html>"#, "span")]
#[case::paragraph(r#"<html><p title="Arbitrary title">Text</p></html>"#, "p")]
fn does_not_use_title_as_tooltip_of_element_whose_role_prohibits_naming(
    #[case] html: &str,
    #[case] html_tag: &str,
) -> TestResult<()> {
    let tree_update = tree_of(html);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq(html_tag)),
                label(): none(),
                tooltip(): none(),
                description(): some(eq("Arbitrary title")),
            })
        ))
    )
}

#[test]
fn does_not_use_title_as_tooltip_of_img_with_empty_alt() -> TestResult<()> {
    let tree_update = tree_of(r#"<html><img alt="" title="Arbitrary title"></html>"#);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("img")),
                label(): none(),
                tooltip(): none(),
                description(): some(eq("Arbitrary title")),
            })
        ))
    )
}

#[test]
fn uses_title_as_tooltip_of_img_in_figure_with_figcaption() -> TestResult<()> {
    let tree_update = tree_of(
        r#"<html><figure><img title="Arbitrary title"><figcaption>Caption</figcaption></figure></html>"#,
    );

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("img")),
                label(): none(),
                tooltip(): some(eq("Arbitrary title")),
            })
        ))
    )
}

#[rstest]
#[case::empty(r#"<html><input title=""></html>"#, "input")]
#[case::spaces(r#"<html><input title="   "></html>"#, "input")]
#[case::tab_and_line_feed(r#"<html><input title="&#9;&#10;"></html>"#, "input")]
#[case::button(r#"<html><button title="   "></button></html>"#, "button")]
fn ignores_blank_title_as_name(#[case] html: &str, #[case] html_tag: &str) -> TestResult<()> {
    let tree_update = tree_of(html);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq(html_tag)),
                label(): none(),
                tooltip(): none(),
                description(): none(),
            })
        ))
    )
}

#[rstest]
#[case::spaces(r#"<html><input title="  Arbitrary   title  "></html>"#)]
#[case::tab(r#"<html><input title="Arbitrary&#9;title"></html>"#)]
#[case::line_feed(r#"<html><input title="Arbitrary&#10;title"></html>"#)]
fn normalizes_the_title_used_as_name(#[case] html: &str) -> TestResult<()> {
    let tree_update = tree_of(html);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("input")),
                tooltip(): some(eq("Arbitrary title")),
            })
        ))
    )
}

#[rstest]
#[case::aria_description(
    r#"<html><input title="Arbitrary title" aria-description="Arbitrary description"></html>"#,
    Some("Arbitrary description")
)]
#[case::aria_describedby(
    r#"<html><span id="arbitrary-element">Arbitrary description</span><input title="Arbitrary title" aria-describedby="arbitrary-element"></html>"#,
    Some("Arbitrary description")
)]
#[case::blank_aria_description(
    r#"<html><input title="Arbitrary title" aria-description="   "></html>"#,
    None
)]
fn uses_title_as_tooltip_alongside_description_from_other_source(
    #[case] html: &str,
    #[case] expected_description: Option<&str>,
) -> TestResult<()> {
    let tree_update = tree_of(html);

    verify_that!(
        tree_update.nodes,
        contains((
            anything(),
            matches_pattern!(AccessKitNode {
                html_tag(): some(eq("input")),
                label(): none(),
                tooltip(): some(eq("Arbitrary title")),
                description(): eq(expected_description),
            })
        ))
    )
}

fn assign_duplicate_id_in_reverse_tree_order(
    document: &mut HtmlDocument,
    id: &str,
    first_in_tree_order: &str,
    second_in_tree_order: &str,
) {
    let first = document
        .query_selector(first_in_tree_order)
        .unwrap()
        .expect(first_in_tree_order);
    let second = document
        .query_selector(second_in_tree_order)
        .unwrap()
        .expect(second_in_tree_order);
    let id_attribute = QualName::new(None, ns!(), local_name!("id"));
    let mut mutator = document.mutate();
    mutator.set_attribute(second, id_attribute.clone(), id);
    mutator.set_attribute(first, id_attribute, id);
}

/// The ID of the only node in the tree with the role.
fn node_id_with_role(tree_update: &TreeUpdate, role: Role) -> TestResult<NodeId> {
    node_id_where(tree_update, &format!("Node with role {role:?}"), |node| {
        node.role() == role
    })
}

/// The ID of the only node in the tree with the HTML tag.
fn node_id_with_tag(tree_update: &TreeUpdate, html_tag: &str) -> TestResult<NodeId> {
    node_id_where(
        tree_update,
        &format!("Node with tag {html_tag:?}"),
        |node| node.html_tag() == Some(html_tag),
    )
}

/// The ID of the only node in the tree with the role `Role::Label` which has the given value,
/// which is its text.
fn label_node_id_with_value(tree_update: &TreeUpdate, value: &str) -> TestResult<NodeId> {
    node_id_where(
        tree_update,
        &format!("Label with value {value:?}"),
        |node| node.role() == Role::Label && node.value() == Some(value),
    )
}

/// The ID of the only node in the tree which satisfies the predicate. Panics, naming
/// `description`, if there is no such node or more than one.
fn node_id_where(
    tree_update: &TreeUpdate,
    description: &str,
    predicate: impl Fn(&AccessKitNode) -> bool,
) -> TestResult<NodeId> {
    let mut ids = tree_update
        .nodes
        .iter()
        .filter(|(_, node)| predicate(node))
        .map(|(id, _)| *id);
    let Some(id) = ids.next() else {
        fail!("Expected to find {description}, but not found. Tree is:\n{tree_update:#?}")?;
        unreachable!();
    };
    verify_that!(ids.next(), none())
        .with_failure_message(|| format!("{description} must be unique in accessibility tree"))?;
    Ok(id)
}

/// The labels of the nodes with the given HTML tag in the tree, in no particular order.
fn labels_of_elements_with_tag<'a>(
    tree_update: &'a TreeUpdate,
    html_tag: &str,
) -> Vec<Option<&'a str>> {
    tree_update
        .nodes
        .iter()
        .filter(|(_, node)| node.html_tag() == Some(html_tag))
        .map(|(_, node)| node.label())
        .collect()
}

fn tree_of(html: &str) -> TreeUpdate {
    let mut document = HtmlDocument::from_html(html, default_document_config());
    document.resolve_at_time_origin();
    document.build_accessibility_tree()
}

fn default_document_config() -> DocumentConfig {
    DocumentConfig {
        viewport: Some(Viewport::new(800, 600, 1.0, ColorScheme::Light)),
        html_parser_provider: Some(Arc::new(HtmlProvider) as _),
        ..Default::default()
    }
}
