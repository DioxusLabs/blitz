//! Checkboxes that never generate a box (`display: none` inside an inline
//! `<label>`, as in DuckDuckGo's image CAPTCHA) can still be toggled by clicking
//! their label.

use blitz_test_harness::Harness;

const HTML: &str = r#"<html><head><style>
    input { display: none }
    input:checked { display: block; position: absolute }
    img { display: inline-block; width: 100px; height: 100px }
</style></head><body><div>
    <label for="a"><input type="checkbox" id="a"><img id="img-a" src="data:,"></label>
</div></body></html>"#;

#[test]
fn clicking_label_toggles_hidden_checkbox() {
    let mut h = Harness::from_html(HTML);
    assert!(h.query("#a:checked").is_none());

    h.click("#img-a");
    assert!(h.query("#a:checked").is_some());

    h.click("#img-a");
    assert!(h.query("#a:checked").is_none());
}

#[test]
fn overflowing_label_does_not_intercept_clicks_on_submit() {
    let mut h = Harness::from_html(
        r#"<!DOCTYPE html><style>
            body { margin: 0 }
            #tile {
                position: relative; overflow: hidden; box-sizing: border-box;
                width: 100px; height: 60px; border: 5px solid; border-radius: 20px;
            }
            label::before {
                content: ""; position: absolute; display: block;
                top: 0; left: 0; width: 100px; height: 120px;
            }
            input { display: none }
            button { display: block; width: 100px; height: 40px }
        </style>
        <form>
            <div id="tile"><label id="label" for="a"><input type="checkbox" id="a"></label></div>
            <button id="submit">Submit</button>
        </form>"#,
    );
    let submit = h.node("#submit");
    let tile = h.node("#tile");
    let label = h.node("#label");

    assert_eq!(h.base().element_from_point(50.0, 80.0), Some(submit));
    assert_eq!(h.base().element_from_point(50.0, 58.0), Some(tile));
    assert_eq!(h.base().element_from_point(6.0, 6.0), Some(tile));
    assert_eq!(h.base().element_from_point(50.0, 30.0), Some(label));
    h.click_at(50.0, 80.0);
    assert!(h.query("#a:checked").is_none());
    h.click_at(50.0, 30.0);
    assert!(h.query("#a:checked").is_some());
}
