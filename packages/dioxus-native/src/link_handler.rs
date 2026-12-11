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
        if options.method != Method::GET {
            return;
        }
        match options.url.scheme() {
            "dioxus" => {
                self.proxy.send_event(BlitzShellEvent::embedder_event(
                    DioxusNativeEvent::Navigate {
                        source_document: options.source_document,
                        route: url_to_route(&options.url),
                    },
                ));
            }
            "http" | "https" | "mailto" => {
                open_external_url(&options.url);
            }
            _ => {}
        }
    }
}
