    // Constructors of `Event` and the interfaces that inherit from it. The object itself is
    // native: it holds the flags that `preventDefault` and `stopPropagation` set.
    const eventProto = Object.getPrototypeOf(__blitz_create_event(""));

    const checkInit = (name, init) => {
        if (init !== undefined && init !== null && typeof init !== "object" && typeof init !== "function") {
            throw new TypeError(`${name}: the init argument is not an object`);
        }
        return init ?? {};
    };

    globalThis.Event = function Event(type, init) {
        if (!new.target) throw new TypeError("Event: please use 'new'");
        if (arguments.length === 0) throw new TypeError("Event: 1 argument required");
        const { bubbles, cancelable, composed } = checkInit("Event", init);
        const event = __blitz_create_event(`${type}`, bubbles, cancelable, composed);
        return Object.setPrototypeOf(event, new.target.prototype);
    };
    Object.defineProperty(Event, "length", { value: 1, configurable: true });
    Object.defineProperty(Event, "prototype", { value: eventProto, writable: false });
    Object.defineProperty(eventProto, "constructor", {
        value: Event,
        writable: true,
        configurable: true,
    });
    for (const [index, name] of ["NONE", "CAPTURING_PHASE", "AT_TARGET", "BUBBLING_PHASE"].entries()) {
        Object.defineProperty(Event, name, { value: index, enumerable: true });
        Object.defineProperty(eventProto, name, { value: index, enumerable: true });
    }

    // `members` maps the members that an interface adds to their default values. A value
    // from the init argument is converted to the type of its default.
    const convertMember = (value, fallback) => {
        switch (typeof fallback) {
            case "boolean": return Boolean(value);
            case "string": return String(value);
            case "number": return Number.isFinite(Number(value)) ? Number(value) : 0;
            default: return value;
        }
    };
    const defineEventInterface = (name, Parent, members) => {
        const iface = class extends Parent {
            constructor(type, init) {
                super(...arguments);
                const values = checkInit(name, init);
                for (const [member, fallback] of Object.entries(members)) {
                    const value = values[member];
                    Object.defineProperty(this, member, {
                        value: value === undefined ? fallback : convertMember(value, fallback),
                        writable: true,
                        configurable: true,
                    });
                }
            }
        };
        Object.defineProperty(iface, "name", { value: name, configurable: true });
        Object.defineProperty(iface, "length", { value: 1, configurable: true });
        globalThis[name] = iface;
    };

    const modifiers = { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
    const animation = { elapsedTime: 0, pseudoElement: "" };
    defineEventInterface("CustomEvent", Event, { detail: null });
    defineEventInterface("SubmitEvent", Event, { submitter: null });
    defineEventInterface("ClipboardEvent", Event, { clipboardData: null });
    defineEventInterface("AnimationEvent", Event, { animationName: "", ...animation });
    defineEventInterface("TransitionEvent", Event, { propertyName: "", ...animation });
    defineEventInterface("UIEvent", Event, { view: null, detail: 0 });
    defineEventInterface("FocusEvent", UIEvent, { relatedTarget: null });
    defineEventInterface("CompositionEvent", UIEvent, { data: "" });
    defineEventInterface("InputEvent", UIEvent, {
        data: null, inputType: "", isComposing: false, dataTransfer: null,
    });
    defineEventInterface("KeyboardEvent", UIEvent, {
        ...modifiers, key: "", code: "", location: 0, repeat: false, isComposing: false,
        charCode: 0, keyCode: 0,
    });
    defineEventInterface("MouseEvent", UIEvent, {
        ...modifiers, screenX: 0, screenY: 0, clientX: 0, clientY: 0, button: 0, buttons: 0,
        relatedTarget: null,
    });
    defineEventInterface("WheelEvent", MouseEvent, {
        deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0,
    });
    defineEventInterface("PointerEvent", MouseEvent, {
        pointerId: 0, width: 1, height: 1, pressure: 0, tangentialPressure: 0,
        tiltX: 0, tiltY: 0, twist: 0, pointerType: "", isPrimary: false,
    });
