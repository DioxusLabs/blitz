    // `MutationObserver`. The native side keeps the observed nodes and the records.
    globalThis.MutationObserver = class MutationObserver {
        #callback;

        constructor(callback) {
            if (typeof callback !== "function") {
                throw new TypeError("MutationObserver: the callback is not a function");
            }
            this.#callback = callback;
        }

        observe(target, options) {
            if (!(target instanceof Node)) {
                throw new TypeError("MutationObserver.observe: argument 1 is not a Node");
            }
            const {
                childList = false, subtree = false,
                attributeOldValue, attributeFilter, characterDataOldValue,
                attributes = attributeOldValue !== undefined || attributeFilter !== undefined,
                characterData = characterDataOldValue !== undefined,
            } = options ?? {};
            if (!childList && !attributes && !characterData) {
                throw new TypeError(
                    "MutationObserver.observe: childList, attributes or characterData must be set",
                );
            }
            if (!attributes && (attributeOldValue || attributeFilter !== undefined)) {
                throw new TypeError("MutationObserver.observe: attributes must not be false");
            }
            if (!characterData && characterDataOldValue) {
                throw new TypeError("MutationObserver.observe: characterData must not be false");
            }
            __blitz_observe_mutations(this, this.#callback, target, {
                childList, subtree, attributes, attributeOldValue,
                characterData, characterDataOldValue,
                attributeFilter: attributeFilter && Array.from(attributeFilter, String),
            });
        }

        disconnect() {
            __blitz_disconnect_mutations(this);
        }

        takeRecords() {
            return __blitz_take_mutation_records(this);
        }
    };
