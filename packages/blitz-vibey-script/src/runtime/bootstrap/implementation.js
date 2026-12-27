    // `document.implementation`. The runtime has one document, so `createHTMLDocument`
    // returns an object that offers the methods of a document for a separate tree. Its
    // nodes belong to `document` (see `ownerDocument`), but they are not connected to it:
    // images do not load and selectors do not find them. jQuery parses markup this way.
    const createHTMLDocument = (title) => {
        // The parent of `<html>`, so that lookups find that element too
        const root = document.createDocumentFragment();
        const documentElement = root.appendChild(document.createElement("html"));
        const child = (name) =>
            [...documentElement.children].find((element) => element.localName === name) ?? null;
        documentElement.appendChild(document.createElement("head"));
        documentElement.appendChild(document.createElement("body"));
        // SVG has `<title>` elements too, which are not meant here
        const findTitle = () => root.querySelector("title:not(svg *)");
        const result = {
            nodeType: 9,
            nodeName: "#document",
            defaultView: null,
            documentElement,
            get head() {
                return child("head");
            },
            get body() {
                return child("body");
            },
            get title() {
                const text = findTitle()?.textContent ?? "";
                return text.split(/[\t\n\f\r ]+/).filter(Boolean).join(" ");
            },
            set title(text) {
                const element = findTitle() ??
                    result.head?.appendChild(document.createElement("title"));
                if (element) element.textContent = String(text);
            },
            getElementById(id) {
                return root.querySelector(`[id="${CSS.escape(String(id))}"]`);
            },
        };
        for (const name of [
            "createElement", "createElementNS", "createTextNode", "createComment",
            "createDocumentFragment",
        ]) {
            result[name] = (...args) => document[name](...args);
        }
        for (const name of [
            "querySelector", "querySelectorAll", "getElementsByTagName", "getElementsByClassName",
        ]) {
            result[name] = (...args) => root[name](...args);
        }
        if (title !== undefined) {
            result.title = title;
        }
        return result;
    };

    globalThis.DOMParser = class DOMParser {
        parseFromString(string, type) {
            if (arguments.length < 2) {
                throw new TypeError("DOMParser.parseFromString: 2 arguments required");
            }
            const markup = String(string);
            switch (String(type)) {
                case "text/html": {
                    const result = createHTMLDocument();
                    // The content of `<html>`: the parser finds or adds `<head>` and `<body>`.
                    // Attributes of an `<html>` tag in the markup are lost.
                    result.documentElement.innerHTML = markup;
                    return result;
                }
                case "text/xml":
                case "application/xml":
                case "application/xhtml+xml":
                case "image/svg+xml":
                    throw new DOMException(
                        "DOMParser: XML is not supported", "NotSupportedError",
                    );
                default:
                    throw new TypeError(`DOMParser: '${type}' is not a supported type`);
            }
        }
    };

    // All nodes belong to the one document, so a node from another tree only has to leave it
    documentProto.adoptNode = function (node) {
        node.parentNode?.removeChild(node);
        return node;
    };
    documentProto.importNode = function (node, deep = false) {
        return node.cloneNode(deep);
    };
    Object.defineProperty(documentProto, "implementation", {
        value: { createHTMLDocument, hasFeature: () => true },
        writable: true,
        configurable: true,
    });
    Object.defineProperty(documentProto, "location", {
        get: () => location,
        set: (url) => { location.href = url; },
        configurable: true,
    });
