use blitz_dom::{DocumentConfig, QualName, ns};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

fn document(html: &str) -> HtmlDocument {
    let mut doc = HtmlDocument::from_html(
        html,
        DocumentConfig {
            viewport: Some(Viewport::new(400, 400, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    );
    doc.resolve(0.0);
    doc
}

fn height_of(doc: &HtmlDocument, selector: &str) -> f32 {
    let node = doc.query_selector(selector).unwrap().unwrap();
    doc.get_node(node).unwrap().final_layout().size.height
}

/// The height of a cell with `height: 40px` and a 2px border, in a table whose
/// `border-collapse` is `table`, where the row says `row` and the cell `cell`.
fn cell_height(table: &str, row: &str, cell: &str) -> f32 {
    let doc = document(&format!(
        r#"<!DOCTYPE html><style>
            body {{ margin: 0; }}
            table {{ border-spacing: 0; border-collapse: {table}; }}
            tr {{ border-collapse: {row}; }}
            td {{ border-collapse: {cell}; border: 2px solid; padding: 0; height: 40px; }}
        </style>
        <table><tr><td id="c">x</td></tr></table>"#
    ));
    height_of(&doc, "#c")
}

/// `border-collapse` applies to tables. Mail style sheets commonly reset it on every
/// cell (`table td { border-collapse: collapse }`) and then set one table back to
/// `separate` for its cells to keep their borders.
#[test]
fn cell_takes_the_border_model_of_its_table() {
    // Separate borders: the cell's own border is part of its box
    assert_eq!(cell_height("separate", "separate", "separate"), 44.0);
    assert_eq!(cell_height("separate", "separate", "collapse"), 44.0);
    assert_eq!(cell_height("separate", "collapse", "collapse"), 44.0);

    // Collapsed borders: the table lays the border out around the cell's box
    let collapsed = cell_height("collapse", "collapse", "collapse");
    assert_ne!(collapsed, 44.0);
    assert_eq!(cell_height("collapse", "collapse", "separate"), collapsed);
    assert_eq!(cell_height("collapse", "separate", "separate"), collapsed);
}

/// A table that changes its border model after its first layout lays its cells out
/// again, whether a cell declares a `border-collapse` of its own, so that its style
/// does not change with the table's, or inherits the table's.
#[test]
fn cell_follows_a_table_that_changes_its_border_model() {
    for cell_rule in ["td { border-collapse: collapse; }", ""] {
        let mut doc = document(&format!(
            r#"<!DOCTYPE html><style>
                body {{ margin: 0; }}
                table {{ border-spacing: 0; }}
                .collapsed {{ border-collapse: collapse; }}
                td {{ border: 2px solid; padding: 0; height: 40px; width: 40px; }}
                {cell_rule}
            </style>
            <table id="t" class="collapsed"><tr><td id="c">x</td></tr></table>"#
        ));
        let table = doc.query_selector("#t").unwrap().unwrap();
        let class = QualName::new(None, ns!(), "class".into());
        let collapsed = height_of(&doc, "#c");
        assert_ne!(collapsed, 44.0, "collapsed, with `{cell_rule}`");

        doc.mutate().clear_attribute(table, class.clone());
        doc.resolve(0.0);
        assert_eq!(height_of(&doc, "#c"), 44.0, "separate, with `{cell_rule}`");

        doc.mutate().set_attribute(table, class, "collapsed");
        doc.resolve(0.0);
        assert_eq!(
            height_of(&doc, "#c"),
            collapsed,
            "collapsed again, with `{cell_rule}`"
        );
    }
}
