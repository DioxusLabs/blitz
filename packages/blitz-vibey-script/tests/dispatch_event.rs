//! `dispatchEvent` and the constructors of `Event` and its sub-interfaces.

use blitz_dom::{Document, DocumentConfig};
use blitz_traits::events::{DomEvent, EventDispatchSource};
use blitz_vibey_script::ScriptDocument;
use keyboard_types::Modifiers;

/// Run `script` in a page with `<div id="parent"><p id="child">`. `log` collects values,
/// which are returned joined by commas.
fn run(script: &str) -> String {
    let mut doc = ScriptDocument::from_html(
        r#"<html><body><div id="parent"><p id="child"></p></div></body></html>"#,
        DocumentConfig::default(),
    );
    doc.eval(&format!(
        r#"
        const log = [];
        const parent_ = document.getElementById("parent");
        const child = document.getElementById("child");
        {script}
        __blitz_send_message(log.map(String).join());
        "#
    ));
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
    doc.take_messages().concat()
}

#[test]
fn event_constructor_sets_the_fields() {
    let log = run(r#"
        const event = new Event("ready", { bubbles: true });
        log.push(event.type, event.bubbles, event.cancelable, event.isTrusted);
        log.push(event.target, event.currentTarget, event.eventPhase, event.defaultPrevented);
        log.push(event instanceof Event, event.constructor === Event);
        "#);
    assert_eq!(log, "ready,true,false,false,null,null,0,false,true,true");
}

#[test]
fn event_constructor_checks_its_arguments() {
    let log = run(r#"
        const fails = (run) => { try { run(); return false; } catch (e) { return e instanceof TypeError; } };
        log.push(fails(() => Event("x")), fails(() => new Event()), fails(() => new Event("x", 1)));
        log.push(fails(() => child.dispatchEvent({ type: "x" })), fails(() => child.dispatchEvent()));
        "#);
    assert_eq!(log, "true,true,true,true,true");
}

#[test]
fn sub_interfaces_inherit_and_convert_their_members() {
    let log = run(r#"
        const custom = new CustomEvent("x", { detail: { id: 7 } });
        log.push(custom.detail.id, custom instanceof Event, new CustomEvent("x").detail);
        const pointer = new PointerEvent("pointerdown", { clientX: "12", shiftKey: 1, pointerType: "pen" });
        log.push(pointer.clientX, pointer.clientY, pointer.shiftKey, pointer.pointerType, pointer.width);
        log.push(pointer instanceof MouseEvent, pointer instanceof UIEvent, pointer instanceof KeyboardEvent);
        log.push(pointer.getModifierState("Shift"));
        class Mine extends CustomEvent { get twice() { return this.detail * 2; } }
        const mine = new Mine("mine", { detail: 4 });
        log.push(mine.twice, mine instanceof Mine, mine.type);
        "#);
    assert_eq!(
        log,
        "7,true,null,12,0,true,pen,1,true,true,false,true,8,true,mine"
    );
}

#[test]
fn dispatch_runs_listeners_up_to_the_window_before_it_returns() {
    let log = run(r#"
        const record = (name) => (event) => log.push(name, event.target.id, event.eventPhase);
        window.addEventListener("ping", record("window"));
        document.addEventListener("ping", record("document"));
        parent_.addEventListener("ping", record("parent"));
        child.addEventListener("ping", record("child"));
        const event = new Event("ping", { bubbles: true });
        log.push(child.dispatchEvent(event), event.target.id, event.currentTarget, event.eventPhase);
        "#);
    assert_eq!(
        log,
        "child,child,2,parent,child,3,document,child,3,window,child,3,true,child,null,0"
    );
}

#[test]
fn prevent_default_decides_the_return_value() {
    let log = run(r#"
        child.addEventListener("ping", (event) => event.preventDefault());
        const cancelable = new Event("ping", { cancelable: true });
        log.push(child.dispatchEvent(cancelable), cancelable.defaultPrevented);
        const fixed = new Event("ping");
        log.push(child.dispatchEvent(fixed), fixed.defaultPrevented);
        "#);
    assert_eq!(log, "false,true,true,false");
}

#[test]
fn stopped_event_can_be_dispatched_again() {
    let log = run(r#"
        parent_.addEventListener("ping", () => log.push("parent"));
        child.addEventListener("ping", (event) => event.stopPropagation(), { once: true });
        const event = new Event("ping", { bubbles: true });
        child.dispatchEvent(event);
        log.push("again");
        child.dispatchEvent(event);
        event.stopPropagation();
        child.dispatchEvent(event);
        "#);
    assert_eq!(log, "again,parent");
}

#[test]
fn window_and_detached_nodes_are_targets_too() {
    let log = run(r#"
        window.onping = (event) => log.push("onping", event.currentTarget === window);
        window.addEventListener("ping", (event) => log.push("listener", event.target === window));
        window.dispatchEvent(new Event("ping"));

        const outer = document.createElement("div");
        const inner = outer.appendChild(document.createElement("p"));
        outer.addEventListener("ping", () => log.push("outer"));
        inner.dispatchEvent(new Event("ping", { bubbles: true }));
        "#);
    assert_eq!(log, "listener,true,onping,true,outer");
}

#[test]
fn nested_dispatch_is_synchronous_and_restores_window_event() {
    let log = run(r#"
        child.addEventListener("inner", () => log.push(window.event.type));
        child.addEventListener("outer", () => {
            log.push("before");
            child.dispatchEvent(new Event("inner"));
            log.push(window.event.type);
        });
        child.dispatchEvent(new Event("outer"));
        log.push(window.event);
        "#);
    assert_eq!(log, "before,inner,outer,undefined");
}

#[test]
fn event_cannot_be_dispatched_while_it_is_being_dispatched() {
    let log = run(r#"
        child.addEventListener("ping", (event) => {
            try { parent_.dispatchEvent(event); } catch (error) { log.push(error.name); }
        });
        log.push(child.dispatchEvent(new Event("ping")));
        "#);
    assert_eq!(log, "InvalidStateError,true");
}

#[test]
fn endless_nested_dispatch_ends_with_an_error() {
    let log = run(r#"
        let calls = 0;
        child.addEventListener("ping", () => {
            calls += 1;
            try { child.dispatchEvent(new Event("ping")); } catch (error) { log.push(error.name); }
        });
        child.dispatchEvent(new Event("ping"));
        log.push(calls);
        "#);
    assert_eq!(log, "RangeError,64");
}

#[test]
fn error_in_a_listener_does_not_stop_the_dispatch() {
    let mut doc = ScriptDocument::from_html("<p id=child></p>", DocumentConfig::default());
    doc.eval(
        r#"
        const child = document.getElementById("child");
        child.addEventListener("ping", () => { throw new Error("broken"); });
        child.addEventListener("ping", () => __blitz_send_message("second"));
        __blitz_send_message(String(child.dispatchEvent(new Event("ping"))));
        "#,
    );
    assert_eq!(doc.take_messages(), vec!["second", "true"]);
    let errors = doc.take_js_errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("broken"), "{errors:?}");
}

#[test]
fn event_of_blitz_cannot_be_dispatched_from_its_own_listener() {
    let mut doc = ScriptDocument::from_html("<p id=child></p>", DocumentConfig::default());
    doc.eval(
        r#"
        document.addEventListener("click", (event) => {
            try { window.dispatchEvent(event); } catch (error) { __blitz_send_message(error.name); }
            __blitz_send_message(String(event.isTrusted));
        });
        "#,
    );
    let target = doc.inner().query_selector("#child").unwrap().unwrap();
    let click = {
        let inner = doc.inner();
        let node = inner.get_node(target).unwrap();
        node.synthetic_click_event(Modifiers::empty())
    };
    let now = doc.clock_now();
    doc.dispatch_dom_event(DomEvent::new(
        target,
        click,
        EventDispatchSource::UserAgent,
        now,
    ));
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
    assert_eq!(doc.take_messages(), vec!["InvalidStateError", "true"]);
}
