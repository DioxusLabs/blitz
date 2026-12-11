use blitz_shell::{BlitzShellEvent, BlitzShellProxy};
use blitz_traits::{
    navigation::{NavigationOptions, NavigationProvider},
    net::{Method, Url},
};

use crate::DioxusNativeEvent;

pub(crate) struct DioxusNativeNavigationProvider {
    proxy: BlitzShellProxy,
}

impl DioxusNativeNavigationProvider {
    pub(crate) fn new(proxy: BlitzShellProxy) -> Self {
        Self { proxy }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NavigationAction {
    InApp {
        source_document: usize,
        route: String,
    },
    External(Url),
    Ignore,
}

impl NavigationAction {
    pub(crate) fn from_options(options: &NavigationOptions) -> Self {
        if options.method != Method::GET {
            return Self::Ignore;
        }
        match options.url.scheme() {
            "dioxus" => Self::InApp {
                source_document: options.source_document,
                route: url_to_route(&options.url),
            },
            "http" | "https" | "mailto" => Self::External(options.url.clone()),
            _ => Self::Ignore,
        }
    }
}

pub(crate) fn open_external_url(url: &Url) -> bool {
    if !matches!(url.scheme(), "http" | "https" | "mailto") {
        return false;
    }
    match webbrowser::open(url.as_str()) {
        Ok(()) => true,
        Err(_err) => {
            #[cfg(feature = "tracing")]
            tracing::error!("Failed to open URL: {}", _err);
            false
        }
    }
}

fn url_to_route(url: &Url) -> String {
    let path = if url.path().is_empty() {
        "/"
    } else {
        url.path()
    };
    let mut route = path.to_string();
    if let Some(query) = url.query() {
        route.push('?');
        route.push_str(query);
    }
    if let Some(fragment) = url.fragment() {
        route.push('#');
        route.push_str(fragment);
    }
    route
}

impl NavigationProvider for DioxusNativeNavigationProvider {
    fn navigate_to(&self, options: NavigationOptions) {
        match NavigationAction::from_options(&options) {
            NavigationAction::InApp {
                source_document,
                route,
            } => {
                self.proxy.send_event(BlitzShellEvent::embedder_event(
                    DioxusNativeEvent::Navigate {
                        source_document,
                        route,
                    },
                ));
            }
            NavigationAction::External(url) => {
                open_external_url(&url);
            }
            NavigationAction::Ignore => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use blitz_dom::{Document, DocumentConfig, NodeId};
    use blitz_traits::events::{DomEvent, DomEventData, EventDispatchSource};
    use blitz_traits::time::Timestamp;
    use dioxus_history::History;
    use dioxus_html::a::a as _;
    use dioxus_html::extensions::AExtension as _;
    use dioxus_html::html;
    use dioxus_html::p::p as _;
    use dioxus_html::{EventsExtension as _, GlobalAttributesExtension as _};
    use dioxus_native_dom::DioxusDocument;
    use dioxus_vdom::view::{ViewExt, fragment};
    use dioxus_vdom::{Element, ScopeId, VirtualDom, provide_context};

    use crate::history::DioxusNativeHistory;

    #[test]
    fn navigation_action_classifies_in_app_external_and_ignored_urls() {
        let cases = [
            (
                "dioxus://index.html/docs/breadcrumb",
                Method::GET,
                NavigationAction::InApp {
                    source_document: 7,
                    route: "/docs/breadcrumb".to_string(),
                },
            ),
            (
                "dioxus://index.html/",
                Method::GET,
                NavigationAction::InApp {
                    source_document: 7,
                    route: "/".to_string(),
                },
            ),
            (
                "dioxus://index.html",
                Method::GET,
                NavigationAction::InApp {
                    source_document: 7,
                    route: "/".to_string(),
                },
            ),
            (
                "dioxus://index.html/docs/search?q=foo&bar=1#results",
                Method::GET,
                NavigationAction::InApp {
                    source_document: 7,
                    route: "/docs/search?q=foo&bar=1#results".to_string(),
                },
            ),
            (
                "dioxus://index.html?q=1",
                Method::GET,
                NavigationAction::InApp {
                    source_document: 7,
                    route: "/?q=1".to_string(),
                },
            ),
            (
                "https://dioxuslabs.com/docs",
                Method::GET,
                NavigationAction::External(Url::parse("https://dioxuslabs.com/docs").unwrap()),
            ),
            (
                "http://example.com/",
                Method::GET,
                NavigationAction::External(Url::parse("http://example.com/").unwrap()),
            ),
            (
                "mailto:hi@example.com",
                Method::GET,
                NavigationAction::External(Url::parse("mailto:hi@example.com").unwrap()),
            ),
            ("javascript:void(0)", Method::GET, NavigationAction::Ignore),
            (
                "dioxus://index.html/submit",
                Method::POST,
                NavigationAction::Ignore,
            ),
        ];

        for (raw_url, method, expected) in cases {
            let options =
                NavigationOptions::new(Url::parse(raw_url).unwrap(), None, 7).set_method(method);
            assert_eq!(
                NavigationAction::from_options(&options),
                expected,
                "{raw_url}"
            );
        }
    }

    #[derive(Default)]
    struct RecordingNavigationProvider {
        actions: Mutex<Vec<NavigationAction>>,
    }

    impl NavigationProvider for RecordingNavigationProvider {
        fn navigate_to(&self, options: NavigationOptions) {
            self.actions
                .lock()
                .unwrap()
                .push(NavigationAction::from_options(&options));
        }
    }

    fn click_node(doc: &mut DioxusDocument, target: NodeId) {
        let click = doc
            .inner
            .borrow()
            .get_node(target)
            .unwrap()
            .synthetic_click_event_data(keyboard_types::Modifiers::empty());
        doc.inner.borrow_mut().queue_event(DomEvent::new(
            target,
            DomEventData::Click(click),
            EventDispatchSource::Input,
            Timestamp::ZERO,
        ));
        doc.poll(None);
    }

    fn element_by_id(doc: &DioxusDocument, id: &str) -> NodeId {
        let inner = doc.inner();
        inner
            .tree()
            .iter()
            .find_map(|(node_id, node)| {
                let el = node.element_data()?;
                (el.attr(blitz_dom::local_name!("id")) == Some(id)).then_some(node_id)
            })
            .unwrap_or_else(|| panic!("missing element #{id}"))
    }

    #[test]
    fn plain_anchor_click_navigates_history_and_respects_prevent_default() {
        fn app() -> Element {
            let route = dioxus_history::history().current_route();
            Ok(fragment()
                .child(html::p.id("route").child(route))
                .child(
                    html::a
                        .id("in-app")
                        .href("/docs/breadcrumb?tab=api#props")
                        .child("Docs"),
                )
                .child(
                    html::a
                        .id("prevented")
                        .href("/blocked")
                        .onclick(|evt: dioxus_html::MouseEvent| evt.prevent_default())
                        .child("Blocked"),
                )
                .child(
                    html::a
                        .id("external")
                        .href("https://dioxuslabs.com")
                        .child("External"),
                )
                .into_vnode())
        }

        let nav = Arc::new(RecordingNavigationProvider::default());
        let mut doc = DioxusDocument::new(
            VirtualDom::new(app),
            DocumentConfig {
                navigation_provider: Some(nav.clone()),
                ..Default::default()
            },
        );

        let history = Rc::new(DioxusNativeHistory::default());
        let history_trait: Rc<dyn History> = history.clone();
        let dirty_flag = Arc::new(AtomicBool::new(false));
        let dirty_flag_cb = Arc::clone(&dirty_flag);
        history.updater(Arc::new(move || {
            dirty_flag_cb.store(true, Ordering::Relaxed);
        }));

        doc.vdom.in_scope(ScopeId::ROOT, || {
            provide_context(history_trait);
            provide_context(history.clone());
        });
        doc.initial_build();

        let route_text = |doc: &DioxusDocument| {
            let id = element_by_id(doc, "route");
            doc.inner().get_node(id).unwrap().text_content()
        };
        assert_eq!(route_text(&doc), "/");

        // 1. Clicking a plain in-app anchor produces an InApp navigation action
        let in_app_id = element_by_id(&doc, "in-app");
        click_node(&mut doc, in_app_id);

        let actions: Vec<_> = nav.actions.lock().unwrap().drain(..).collect();
        assert_eq!(
            actions,
            vec![NavigationAction::InApp {
                source_document: doc.inner().id(),
                route: "/docs/breadcrumb?tab=api#props".to_string(),
            }]
        );

        // Delivering the event to DioxusNativeHistory updates the route and fires updater
        let NavigationAction::InApp { route, .. } = &actions[0] else {
            unreachable!()
        };
        assert!(history.navigate(route.clone()));
        assert!(dirty_flag.swap(false, Ordering::Relaxed));
        doc.vdom.mark_dirty(ScopeId::APP);
        doc.poll(None);
        assert_eq!(route_text(&doc), "/docs/breadcrumb?tab=api#props");

        // 2. Clicking an anchor whose onclick calls prevent_default() does not navigate
        let prevented_id = element_by_id(&doc, "prevented");
        click_node(&mut doc, prevented_id);
        assert!(nav.actions.lock().unwrap().is_empty());
        assert_eq!(history.current_route(), "/docs/breadcrumb?tab=api#props");

        // 3. Clicking an external anchor produces an External action and leaves history unchanged
        let external_id = element_by_id(&doc, "external");
        click_node(&mut doc, external_id);
        let actions: Vec<_> = nav.actions.lock().unwrap().drain(..).collect();
        assert_eq!(
            actions,
            vec![NavigationAction::External(
                Url::parse("https://dioxuslabs.com/").unwrap()
            )]
        );
        assert_eq!(history.current_route(), "/docs/breadcrumb?tab=api#props");
    }
}
