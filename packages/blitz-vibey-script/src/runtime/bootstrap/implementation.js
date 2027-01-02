    // `document.implementation`. The runtime has one document, so `createHTMLDocument`
    // returns an object that offers the methods of a document for a separate tree. Its
    // nodes belong to `document` (see `ownerDocument`), but they are not connected to it:
    // images do not load and selectors do not find them. jQuery parses markup this way.
    const createHTMLDocument = (title) => {
        // The parent of `<html>`, so that lookups find that element too
        const root = document.createDocumentFragment();
        const documentElement = root.appendChild(document.createElement("html"));
        const head = documentElement.appendChild(document.createElement("head"));
        const body = documentElement.appendChild(document.createElement("body"));
        if (title !== undefined) {
            head.appendChild(document.createElement("title")).textContent = String(title);
        }
        const result = {
            nodeType: 9,
            nodeName: "#document",
            defaultView: null,
            documentElement,
            head,
            body,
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
        return result;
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
