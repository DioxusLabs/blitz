use blitz_test_harness::Harness;

#[test]
fn inline_flex_shrinks_to_fit() {
    assert_inline_box_shrinks_to_fit("inline-flex");
}

#[test]
fn inline_grid_shrinks_to_fit() {
    assert_inline_box_shrinks_to_fit("inline-grid");
}

fn assert_inline_box_shrinks_to_fit(display: &str) {
    let harness = Harness::from_html(&format!(
        r##"<style>
              body {{ margin: 0; font: 16px/20px sans-serif; }}
              div {{ width: 300px; }}
              a {{ display: {display}; grid-template-columns: 1fr; }}
            </style>
            <div><a id="long" href="#">A very long issue title that does not fit on one line in a narrow notification card</a></div>
            <div><a id="short" href="#">Title</a></div>
            <div><a id="empty" href="#"></a></div>
            <div><a id="unbreakable" href="#" style="white-space: nowrap">A very long issue title that does not fit on one line in a narrow notification card</a></div>"##,
    ));

    let long = harness.layout_rect("#long");
    let short = harness.layout_rect("#short");
    let empty = harness.layout_rect("#empty");
    let unbreakable = harness.layout_rect("#unbreakable");

    assert_eq!(long.width, 300.0, "{display}");
    assert!(long.height > short.height, "{display}: {long:?}");
    assert!(
        short.width > 0.0 && short.width < 300.0,
        "{display}: {short:?}"
    );
    assert_eq!(short.height, 20.0, "{display}");
    assert_eq!((empty.width, empty.height), (0.0, 0.0), "{display}");
    assert!(unbreakable.width > 300.0, "{display}: {unbreakable:?}");
    assert_eq!(unbreakable.height, 20.0, "{display}");
}
