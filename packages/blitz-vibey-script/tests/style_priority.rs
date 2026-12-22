//! `CSSStyleDeclaration` priority: `getPropertyPriority()`, and `setProperty()` replacing an `!important` declaration.

use blitz_dom::DocumentConfig;
use blitz_vibey_script::ScriptDocument;

fn run(html: &str) -> Vec<String> {
    let mut doc = ScriptDocument::from_html(html, DocumentConfig::default());
    doc.execute_scripts();
    let errors = doc.take_js_errors();
    assert!(errors.is_empty(), "{errors:?}");
    doc.take_messages()
}

#[test]
fn set_property_replaces_an_important_declaration() {
    let messages = run(r#"
        <div id="a" style="visibility: hidden !important"></div>
        <script>
            var style = document.getElementById("a").style;
            var before = style.getPropertyPriority("visibility");
            style.setProperty("visibility", "visible");
            __blitz_send_message([before, style.getPropertyValue("visibility"), "[" + style.getPropertyPriority("visibility") + "]"].join(" "));
        </script>
    "#);
    assert_eq!(messages, ["important visible []"]);
}
