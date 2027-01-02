    // `matchMedia()`, `MediaQueryList` and `MediaQueryListEvent`:
    // https://drafts.csswg.org/cssom-view/#the-mediaquerylist-interface
    //
    // Lists are evaluated natively whenever `matches` is read. A list that has a
    // listener is also observed: `ScriptDocument::poll` calls `reportChanges`,
    // which fires `change` at every observed list whose result has flipped.
    const mediaQueryLists = new WeakMap();
    // Observed lists only, so that lists nobody listens to can be collected
    const observedLists = new Set();
    let nextListId = 0;

    globalThis.MediaQueryListEvent = class MediaQueryListEvent {
        constructor(type, init = {}) {
            if (arguments.length === 0) throw new TypeError("MediaQueryListEvent: a type is required");
            this.type = String(type);
            this.media = init.media === undefined ? "" : String(init.media);
            this.matches = Boolean(init.matches);
            this.bubbles = Boolean(init.bubbles);
            this.cancelable = Boolean(init.cancelable);
            this.target = null;
            this.currentTarget = null;
        }
    };
    Object.setPrototypeOf(MediaQueryListEvent.prototype, globalThis.Event.prototype);

    const reportChanges = () => {
        // Update every list before calling any listener, so that the lists agree
        // with each other inside of a listener. Events fire in creation order.
        const changed = [];
        for (const list of observedLists) {
            const data = mediaQueryLists.get(list);
            const matches = __blitz_media_query_matches(data.query);
            if (matches !== data.reported) {
                data.reported = matches;
                changed.push([list, data]);
            }
        }
        changed.sort(([, a], [, b]) => a.id - b.id);
        for (const [list, data] of changed) {
            const event = new MediaQueryListEvent("change", { media: list.media, matches: data.reported });
            event.target = event.currentTarget = list;
            // Capturing listeners run first, even at the target
            const listeners = [...data.listeners].sort((a, b) => b.capture - a.capture);
            for (const listener of listeners) {
                if (listener.removed) continue;
                if (listener.once) removeListener(list, listener.callback, listener.capture);
                try {
                    const { callback } = listener;
                    if (typeof callback === "function") {
                        callback.call(list, event);
                    } else {
                        callback.handleEvent(event);
                    }
                } catch (error) {
                    __blitz_report_exception(error);
                }
            }
            event.currentTarget = null;
        }
        return changed.length > 0;
    };

    const updateObservation = (list, data) => {
        const observe = data.listeners.length > 0;
        if (observe === observedLists.has(list)) return;
        if (observe) {
            // Changes from before the list had a listener are not reported
            data.reported = __blitz_media_query_matches(data.query);
            observedLists.add(list);
        } else {
            observedLists.delete(list);
        }
        __blitz_set_media_query_reporter(observedLists.size > 0 ? reportChanges : null);
    };

    const addListener = (list, callback, capture, once) => {
        const data = mediaQueryLists.get(list);
        const isObject = typeof callback === "function" || (typeof callback === "object" && callback !== null);
        if (!isObject || data.listeners.some((l) => l.callback === callback && l.capture === capture)) return;
        data.listeners.push({ callback, capture, once, removed: false });
        updateObservation(list, data);
    };

    const removeListener = (list, callback, capture) => {
        const data = mediaQueryLists.get(list);
        const index = data.listeners.findIndex((l) => l.callback === callback && l.capture === capture);
        if (index === -1) return;
        data.listeners.splice(index, 1)[0].removed = true;
        updateObservation(list, data);
    };

    const isCapture = (options) =>
        Boolean(typeof options === "object" && options !== null ? options.capture : options);

    globalThis.MediaQueryList = function () {
        throw new TypeError("Illegal constructor");
    };
    MediaQueryList.prototype = Object.create(globalThis.EventTarget.prototype, {
        constructor: { value: MediaQueryList, writable: true, configurable: true },
        [Symbol.toStringTag]: { value: "MediaQueryList", configurable: true },
    });
    Object.defineProperties(MediaQueryList.prototype, Object.getOwnPropertyDescriptors({
        get media() {
            return __blitz_media_query_text(mediaQueryLists.get(this).query);
        },
        get matches() {
            return __blitz_media_query_matches(mediaQueryLists.get(this).query);
        },
        get onchange() {
            return mediaQueryLists.get(this).onchange;
        },
        set onchange(handler) {
            const data = mediaQueryLists.get(this);
            data.onchange = typeof handler === "function" ? handler : null;
            // One wrapper per list keeps the handler's place among the listeners
            // when it is replaced, and apart from the same function in addListener
            data.onchangeListener ??= function (event) {
                return data.onchange.call(this, event);
            };
            if (data.onchange) {
                addListener(this, data.onchangeListener, false, false);
            } else {
                removeListener(this, data.onchangeListener, false);
            }
        },
        addEventListener(type, callback, options) {
            if (String(type) !== "change") return;
            addListener(this, callback, isCapture(options), Boolean(options?.once));
        },
        removeEventListener(type, callback, options) {
            if (String(type) === "change") removeListener(this, callback, isCapture(options));
        },
        addListener(callback) {
            addListener(this, callback, false, false);
        },
        removeListener(callback) {
            removeListener(this, callback, false);
        },
    }));

    globalThis.matchMedia = function matchMedia(query) {
        if (arguments.length === 0) throw new TypeError("matchMedia: a query is required");
        const list = Object.create(MediaQueryList.prototype);
        mediaQueryLists.set(list, {
            id: nextListId++,
            query: __blitz_parse_media_query(String(query)),
            reported: false,
            listeners: [],
            onchange: null,
            onchangeListener: null,
        });
        return list;
    };
