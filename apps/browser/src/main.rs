// On Windows do NOT show a console window when opening the app
#![cfg_attr(all(not(test), target_os = "windows"), windows_subsystem = "windows")]
#![allow(clippy::collapsible_if)]

//! A web browser with UI powered by Dioxus Native and content rendering powered by Blitz

#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::sync::Arc;

use blitz_traits::net::{Request, Url};
use dioxus_native::{NodeHandle, WindowAttributes, prelude::*, use_back_button};
use tokio::sync::mpsc;

#[cfg(target_os = "macos")]
use dioxus_native::winit::platform::macos::WindowAttributesMacOS;

pub(crate) type StdNetProvider = blitz_net::Provider;

mod about_pages;
mod browser_history;
#[cfg(any(feature = "screenshot", feature = "capture"))]
mod capture;
mod document_loader;
mod favicon;
mod fps_overlay;
mod history;
mod icons;
mod nav;
mod status_bar;
mod tab;
mod tab_strip;
mod toolbar;
mod url_suggestions;

use about_pages::AboutPage;
use browser_history::{BrowsingHistory, HistoryService, HistoryStore, MAX_HISTORY_ENTRIES};
#[cfg(target_os = "windows")]
use dioxus_native::winit::platform::windows::WinIcon;
use history::NewTabRequests;
use status_bar::StatusBar;
use tab::{Tab, TabId, TabStoreImplExt, TabWebView, active_tab, open_tab, tab_display_title};
use tab_strip::TabStrip;
use toolbar::Toolbar;
use url_suggestions::provide_url_suggester;

static BROWSER_UI_STYLES: Asset = asset!("../assets/browser.css");
pub(crate) const IS_MOBILE: bool = cfg!(any(target_os = "android", target_os = "ios"));

/// Entry points for running inside an Android `View`: the Java `BrowserView` class creates the
/// application when the view is created, and the view's callbacks then drive it.
#[cfg(all(target_os = "android", feature = "android-view"))]
mod android_view {
    use dioxus_native::winit_android_view::EventLoop;
    use dioxus_native::winit_android_view::android_view::jni::sys::{JNI_VERSION_1_6, jint, jlong};
    use dioxus_native::winit_android_view::android_view::jni::{self, JNIEnv};
    use dioxus_native::winit_android_view::android_view::{Context, View, register_view_class};
    use std::ffi::c_void;

    extern "system" fn new_view_peer<'local>(
        mut env: JNIEnv<'local>,
        view: View<'local>,
        context: Context<'local>,
    ) -> jlong {
        // Crates like `dioxus-asset-resolver` and `rustls-platform-verifier` find the JVM and
        // the application context through `ndk-context`, which `android-activity` would
        // otherwise have initialized.
        static NDK_CONTEXT: std::sync::Once = std::sync::Once::new();
        NDK_CONTEXT.call_once(|| {
            let app_context = env
                .call_method(
                    &context.0,
                    "getApplicationContext",
                    "()Landroid/content/Context;",
                    &[],
                )
                .unwrap()
                .l()
                .unwrap();
            let app_context = env.new_global_ref(app_context).unwrap();
            let vm = env.get_java_vm().unwrap();
            unsafe {
                ndk_context::initialize_android_context(
                    vm.get_java_vm_pointer().cast(),
                    app_context.as_obj().as_raw().cast(),
                );
            }
            std::mem::forget(app_context);
        });

        EventLoop::with_current(&mut env, &view, &context, super::main)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn JNI_OnLoad(vm: *mut jni::sys::JavaVM, _: *mut c_void) -> jint {
        android_logger::init_once(
            android_logger::Config::default()
                .with_max_level(log::LevelFilter::Info)
                .with_tag("blitz"),
        );
        std::panic::set_hook(Box::new(|info| log::error!("{info}")));
        // When not built by `dx`, `asset!()`s are not bundled: like with `cargo run`, they are
        // referred to by their source path (under which the Gradle project packages them).
        if option_env!("DX_PRODUCT_NAME").is_none() {
            unsafe { std::env::set_var("CARGO_MANIFEST_DIR", env!("CARGO_MANIFEST_DIR")) };
        }
        let vm = unsafe { jni::JavaVM::from_raw(vm) }.unwrap();
        let mut env = vm.get_env().unwrap();
        register_view_class(&mut env, "dev/dioxus/main/BrowserView", new_view_peer);
        JNI_VERSION_1_6
    }
}

#[unsafe(no_mangle)]
#[cfg(all(target_os = "android", feature = "android-activity"))]
pub fn android_main(android_app: dioxus_native::AndroidApp) {
    dioxus_native::set_android_app(android_app);
    main()
}

#[derive(Clone)]
pub(crate) struct CliInitialUrl(pub Option<Url>);

fn parse_cli_url(s: &str) -> Option<Url> {
    if let Ok(url) = Url::parse(s) {
        return Some(url);
    }
    if s.contains('.') && !s.contains(' ') {
        if let Ok(url) = Url::parse(&format!("https://{s}")) {
            return Some(url);
        }
    }
    None
}

// In the library target (for Android), `main` is called by `android_view` rather than being the
// entry point
#[allow(dead_code)]
fn main() {
    #[cfg(feature = "tracing")]
    tracing_subscriber::fmt::init();

    let cli_url = std::env::args().skip(1).find_map(|a| parse_cli_url(&a));

    let window_attributes = WindowAttributes::default();
    #[cfg(target_os = "windows")]
    let window_attributes = window_attributes
        .with_window_icon(WinIcon::from_resource(32512, None).map(Into::into).ok());
    #[cfg(target_os = "macos")]
    let window_attributes = window_attributes.with_platform_attributes(Box::new(
        WindowAttributesMacOS::default()
            .with_titlebar_transparent(true)
            .with_fullsize_content_view(true)
            .with_title_hidden(true)
            .with_unified_titlebar(true),
    ));

    let initial_url_ctx = CliInitialUrl(cli_url);
    let contexts: Vec<Box<dyn Fn() -> Box<dyn std::any::Any> + Send + Sync>> =
        vec![Box::new(move || {
            Box::new(initial_url_ctx.clone()) as Box<dyn std::any::Any>
        })];

    // The toolbar handles the devtools shortcuts itself, to inspect the active
    // tab rather than the browser UI
    let config = dioxus_native::Config::new()
        .with_window_attributes(window_attributes)
        .with_devtools_shortcuts([]);

    dioxus_native::launch_cfg(app, contexts, vec![Box::new(config)])
}

fn app() -> Element {
    let home_url = use_hook(|| AboutPage::NewTab.parsed_url());
    let cli_initial_url = use_hook(|| try_consume_context::<CliInitialUrl>().and_then(|c| c.0));
    let net_provider = use_context::<Arc<StdNetProvider>>();

    let url_input_handle: Signal<Option<NodeHandle>> = use_signal(|| None);
    let url_input_value = use_signal(|| home_url.to_string());

    let history_store: HistoryStore = use_hook(HistoryStore::open);

    // Synchronous on purpose: the toolbar's URL suggestions read from this
    // store on first render, so the entries need to be present before the
    // tree mounts. The read is a single sqlite query capped at
    // MAX_HISTORY_ENTRIES rows and runs once per process.
    let browsing_history: Store<BrowsingHistory> = {
        let history_store = history_store.clone();
        use_store(move || {
            BrowsingHistory::from_entries(history_store.load_recent(MAX_HISTORY_ENTRIES))
        })
    };

    let history_service = HistoryService::new(browsing_history, history_store);
    use_context_provider(|| history_service.clone());
    provide_url_suggester(browsing_history);

    let tabs: Store<Vec<Tab>> = use_store(Vec::new);
    let mut active_tab_id: Signal<TabId> = use_hook(|| {
        let first_tab_url = cli_initial_url.clone().unwrap_or_else(|| home_url.clone());
        let tab = open_tab(tabs, Request::get(first_tab_url), net_provider.clone());
        Signal::new(tab.tab_id())
    });

    let open_new_tab = use_callback(move |req: Request| {
        let new_id = open_tab(tabs, req, net_provider.clone());
        active_tab_id.set(new_id.tab_id());
        if let Some(handle) = url_input_handle() {
            drop(handle.set_focus(true));
        }
    });

    use_context_provider(|| {
        let (tx, mut rx) = mpsc::unbounded_channel();
        spawn(async move {
            while let Some(req) = rx.recv().await {
                open_new_tab(req);
            }
        });
        NewTabRequests(tx)
    });

    // Navigate back in the active tab's history when the (Android) hardware
    // back button is pressed. `go_back` is a no-op when there is no history to
    // go back to.
    use_back_button(move || {
        active_tab(tabs, active_tab_id()).go_back();
    });

    // HACK: Winit doesn't support "safe area" on Android yet.
    // So we just hardcode a fallback safe area.
    // An Android `View` is laid out inside the system bars, so it doesn't need one.
    const NEEDS_PAD: bool = cfg!(all(target_os = "android", not(feature = "android-view")));
    const TOP_PAD: &str = if NEEDS_PAD { "30px" } else { "0px" };
    const BOTTOM_PAD: &str = if NEEDS_PAD { "44px" } else { "0px" };

    let show_fps: Signal<bool> = use_signal(|| false);

    let fps_overlay_el = rsx!(if show_fps() {
        fps_overlay::FpsOverlay {}
    });

    let window_title = tab_display_title(active_tab(tabs, active_tab_id()));

    rsx!(
        div {
            id: "frame",
            style: "--safe-area-top: {TOP_PAD}; padding-top: {TOP_PAD}; padding-bottom: {BOTTOM_PAD};",
            class: if IS_MOBILE { "mobile" } else { "" },
            onmounted: set_devtools_title,
            title { "{window_title}" }
            document::Link { rel: "stylesheet", href: BROWSER_UI_STYLES }
            TabStrip {
                tabs,
                active_tab_id,
                home_url,
                open_new_tab,
            }
            Toolbar {
                url_input_handle,
                url_input_value,
                tabs,
                active_tab_id,
                open_new_tab,
                show_fps,
            }
            for tab in tabs.iter() {
                TabWebView {
                    key: "{tab.tab_id()}",
                    tabs,
                    tab_id: tab.tab_id(),
                    active_tab_id,
                }
            }
            {fps_overlay_el}
            StatusBar { tabs, active_tab_id }
        }
    )
}

/// Name the browser UI's document in devtools: its `<title>` is the active
/// tab's title (for the window titlebar), which would make it look like the page
#[allow(unused_variables)]
fn set_devtools_title(evt: Event<MountedData>) {
    #[cfg(feature = "devtools")]
    if let Some(handle) = evt.downcast::<NodeHandle>() {
        handle
            .doc_mut()
            .set_devtools_title(Some("Blitz Browser UI".to_string()));
    }
}
