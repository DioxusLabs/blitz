use std::sync::{Arc, Mutex};

use blitz_render::{RenderOptions, ResourceFetcher, parse_color, render};

fn options() -> RenderOptions {
    RenderOptions {
        width: 20,
        height: Some(10),
        system_fonts: false,
        ..Default::default()
    }
}

#[test]
fn size_and_scale() {
    let html = "<body style='margin:0;background:rgb(255,0,0)'>";
    let image = render(
        html,
        &RenderOptions {
            scale: 2.0,
            ..options()
        },
        None,
    )
    .unwrap();
    assert_eq!((image.width, image.height, image.scale), (40, 20, 2.0));
    assert_eq!(image.data, [255, 0, 0, 255].repeat(40 * 20));
    assert!(image.to_png().unwrap().starts_with(b"\x89PNG"));
}

#[test]
fn height_from_document() {
    let html = "<body style='margin:0'><div style='height:35px'>";
    let image = render(
        html,
        &RenderOptions {
            height: None,
            ..options()
        },
        None,
    )
    .unwrap();
    assert_eq!(image.height, 35);
}

#[test]
fn background() {
    let image = render(
        "",
        &RenderOptions {
            background: None,
            ..options()
        },
        None,
    )
    .unwrap();
    assert!(image.data.iter().all(|byte| *byte == 0));

    let image = render(
        "",
        &RenderOptions {
            background: Some(parse_color("#00f").unwrap()),
            ..options()
        },
        None,
    )
    .unwrap();
    assert_eq!(&image.data[..4], [0, 0, 255, 255]);
}

#[test]
fn fetcher_is_called_with_absolute_urls() {
    let urls = Arc::new(Mutex::new(Vec::new()));
    let fetcher: Arc<dyn ResourceFetcher> = Arc::new({
        let urls = urls.clone();
        move |url: &str| {
            urls.lock().unwrap().push(url.to_string());
            if url.ends_with("style.css") {
                Ok(b"body { margin: 0; background: rgb(0, 255, 0) }".to_vec())
            } else {
                Err("not found".into())
            }
        }
    });
    let html = "<link rel=stylesheet href=style.css><img src=missing.png>";
    let image = render(
        html,
        &RenderOptions {
            base_url: Some("https://example.com/dir/".into()),
            ..options()
        },
        Some(fetcher),
    )
    .unwrap();
    assert_eq!(&image.data[..4], [0, 255, 0, 255]);
    let mut urls = urls.lock().unwrap().clone();
    urls.sort();
    assert_eq!(
        urls,
        [
            "https://example.com/dir/missing.png",
            "https://example.com/dir/style.css"
        ]
    );
}

#[test]
fn invalid_options() {
    for invalid in [
        RenderOptions {
            width: 0,
            ..options()
        },
        RenderOptions {
            scale: 0.0,
            ..options()
        },
        RenderOptions {
            scale: 10000.0,
            ..options()
        },
        RenderOptions {
            base_url: Some("not a url".into()),
            ..options()
        },
    ] {
        assert!(render("", &invalid, None).is_err());
    }
}
