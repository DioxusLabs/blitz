(function (log, parseUrl, setUrl) {
    const define = (name, value) =>
        Object.defineProperty(globalThis, name, { value, writable: true, configurable: true });
    const print = (...args) => log(args.map(String).join(" "));
    const console = {};
    for (const name of ["log", "info", "warn", "error", "debug", "trace"]) console[name] = print;
    console.assert = (ok, ...args) => { if (!ok) print("Assertion failed:", ...args); };
    for (const name of ["group", "groupCollapsed", "groupEnd", "time", "timeEnd", "table", "dir"]) console[name] = () => {};
    define("console", console);
    define("queueMicrotask", (callback) => {
        if (typeof callback !== "function") throw new TypeError("queueMicrotask requires a function");
        Promise.resolve().then(() => { callback(); });
    });

    const PARTS = ["href", "protocol", "username", "password", "host", "hostname", "port", "pathname", "search", "hash", "origin"];
    class URL {
        #parts;
        constructor(url, base) {
            this.#parts = parseUrl(String(url), base === undefined ? undefined : String(base));
            if (!this.#parts) throw new TypeError("Invalid URL");
        }
        static canParse(url, base) { return !!parseUrl(String(url), base === undefined ? undefined : String(base)); }
        static parse(url, base) { return URL.canParse(url, base) ? new URL(url, base) : null; }
        toString() { return this.#parts[0]; }
        toJSON() { return this.#parts[0]; }
        static {
            PARTS.forEach((name, index) => Object.defineProperty(URL.prototype, name, {
                enumerable: true,
                configurable: true,
                get() { return this.#parts[index]; },
                set: name === "origin" ? undefined : function (value) {
                    const parts = setUrl(this.#parts[0], name, String(value));
                    if (parts) this.#parts = parts;
                    else if (name === "href") throw new TypeError("Invalid URL");
                },
            }));
        }
    }
    define("URL", URL);
})
