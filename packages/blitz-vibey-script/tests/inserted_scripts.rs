//! `<script>` elements inserted by JS run once, when they are first connected (HTML's "prepare the script element").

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
fn an_inserted_script_runs_when_connected() {
    let messages = run(r#"
        <div id="host"></div>
        <script>
            var script = document.createElement("script");
            script.textContent = "__blitz_send_message('ran')";
            __blitz_send_message("before");
            document.getElementById("host").appendChild(script);
            __blitz_send_message("after");
        </script>
    "#);
    assert_eq!(messages, ["before", "ran", "after"]);
}

#[test]
fn a_script_runs_once_however_often_it_is_moved() {
    let messages = run(r#"
        <div id="a"></div><div id="b"></div>
        <script>
            var script = document.createElement("script");
            script.textContent = "__blitz_send_message('ran')";
            document.getElementById("a").appendChild(script);
            document.getElementById("b").insertBefore(script, null);
            document.getElementById("a").append(script);
        </script>
    "#);
    assert_eq!(messages, ["ran"]);
}

#[test]
fn a_parser_inserted_script_moved_by_script_does_not_run_again() {
    let messages = run(r#"
        <div id="a"></div>
        <script id="first">__blitz_send_message('first')</script>
        <script>document.getElementById("a").appendChild(document.getElementById("first"));</script>
    "#);
    assert_eq!(messages, ["first"]);
}

#[test]
fn a_disconnected_script_waits_until_it_is_connected() {
    let messages = run(r#"
        <div id="host"></div>
        <script>
            var holder = document.createElement("div");
            var script = document.createElement("script");
            script.textContent = "__blitz_send_message('ran')";
            holder.appendChild(script);
            __blitz_send_message("detached");
            document.getElementById("host").appendChild(holder);
        </script>
    "#);
    assert_eq!(messages, ["detached", "ran"]);
}

#[test]
fn a_template_copy_runs_its_scripts_when_inserted_and_inner_html_never_does() {
    let messages = run(r#"
        <template id="t"><p>copy</p><script>__blitz_send_message('from template')</script></template>
        <div id="host"></div><div id="other"></div>
        <script>
            document.getElementById("host").appendChild(document.getElementById("t").content.cloneNode(true));
            document.getElementById("other").innerHTML = "<script>__blitz_send_message('from innerHTML')<\/script>";
        </script>
    "#);
    assert_eq!(messages, ["from template"]);
}

#[test]
fn data_blocks_never_run() {
    let messages = run(r#"
        <div id="host"></div>
        <script>
            var data = document.createElement("script");
            data.setAttribute("type", "application/json");
            data.textContent = "__blitz_send_message('ran')";
            document.getElementById("host").appendChild(data);
        </script>
    "#);
    assert!(messages.is_empty(), "{messages:?}");
}

#[test]
fn a_copied_script_takes_the_original_s_text_and_attributes() {
    // A loader that defers its scripts runs them this way: a copy of each, with its text and attributes.
    let messages = run(r#"
        <script type="text/deferred" async>__blitz_send_message('deferred ran')</script>
        <script>
            var old = document.querySelector('script[type="text/deferred"]');
            var copy = document.createElement("script");
            for (var i = 0; i < old.attributes.length; i++) copy.setAttribute(old.attributes[i].name, old.attributes[i].value);
            copy.removeAttribute("type");
            copy.async = old.hasAttribute("async");
            copy.text = old.text;
            __blitz_send_message(String(copy.async) + " " + (copy.text === old.text));
            old.replaceWith(copy);
        </script>
    "#);
    assert_eq!(messages, ["true true", "deferred ran"]);
}

#[test]
fn a_clone_of_a_script_that_ran_does_not_run() {
    let messages = run(r#"
        <div id="host"></div>
        <script id="s">__blitz_send_message("ran")</script>
        <script>
            var s = document.getElementById("s");
            document.getElementById("host").appendChild(s.cloneNode(true));
            var wrapper = document.createElement("div");
            wrapper.appendChild(s.cloneNode(true));
            document.getElementById("host").appendChild(wrapper.cloneNode(true));
        </script>
    "#);
    assert_eq!(messages, ["ran"]);
}

#[test]
fn appending_a_node_into_its_own_child_does_not_hang() {
    // Pre-insertion validity isn't checked, so this leaves a cycle; looking for scripts to run must still end.
    let messages = run(r#"
        <div id="a"><div id="b"></div></div>
        <script>
            document.getElementById("b").appendChild(document.getElementById("a"));
            __blitz_send_message("done");
        </script>
    "#);
    assert_eq!(messages, ["done"]);
}

#[test]
fn a_script_removed_by_an_earlier_one_in_the_same_insertion_does_not_run() {
    let messages = run(r#"
        <script>
            window.second = document.createElement("script");
            var first = document.createElement("script");
            first.textContent = "window.second.remove(); __blitz_send_message('first')";
            second.textContent = "__blitz_send_message('second')";
            document.body.append(first, second);
        </script>
    "#);
    assert_eq!(messages, ["first"]);
}

#[test]
fn an_inner_html_script_never_runs_even_when_moved() {
    let messages = run(r#"
        <div id="box"></div>
        <script>
            var box = document.getElementById("box");
            box.innerHTML = "<script>__blitz_send_message('ran')<\/script>";
            document.body.appendChild(box.firstChild);
            __blitz_send_message("done");
        </script>
    "#);
    assert_eq!(messages, ["done"]);
}

#[test]
fn language_and_mime_types_decide_what_runs() {
    let messages = run(r#"
        <div id="host"></div>
        <script>
            function add(attrs, label) {
                var s = document.createElement("script");
                for (var name in attrs) s.setAttribute(name, attrs[name]);
                s.textContent = "__blitz_send_message('" + label + "')";
                document.getElementById("host").appendChild(s);
            }
            add({ type: "text/ecmascript" }, "ecmascript");
            add({ language: "vbscript" }, "vbscript");
            add({ language: "javascript" }, "language javascript");
            add({ type: "text/javascript; charset=utf-8" }, "with params");
            add({ type: " TEXT/JAVASCRIPT " }, "case and spaces");
        </script>
    "#);
    assert_eq!(
        messages,
        ["ecmascript", "language javascript", "case and spaces"]
    );
}
