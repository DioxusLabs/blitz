//! HTML to RGBA rendering. Nothing in here touches the Python interpreter.

use std::sync::{Arc, LazyLock, Mutex};

use anyrender::{AntiAliasing, PaintScene as _, render_to_buffer};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{DocumentConfig, FontContext};
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::shell::{ColorScheme, Viewport};
use color::{AlphaColor, Srgb};
use fontique::{Blob, Collection, CollectionOptions, SourceCache};
use peniko::Fill;
use peniko::kurbo::Rect;

use crate::net::PyNetProvider;

/// The largest width or height (in physical pixels) that the renderer supports.
pub(crate) const MAX_DIMENSION: u32 = u16::MAX as u32;

/// The viewport height (in CSS pixels) that a document is laid out against when the
/// output height is taken from the document.
const AUTO_VIEWPORT_HEIGHT: u32 = 600;

/// An upper bound on the number of times the document is resolved while its resources
/// load. Each pass can only start requests for resources discovered by the previous one
/// (e.g. a font used by a stylesheet), so real documents need only a handful.
const MAX_RESOLVE_PASSES: usize = 32;

pub(crate) struct RenderOptions {
    /// Viewport width in CSS pixels
    pub width: u32,
    /// Viewport height in CSS pixels. `None` sizes the output to the document's height.
    pub height: Option<u32>,
    pub scale: f32,
    pub base_url: Option<String>,
    /// Fill painted below the document. `None` leaves the image transparent.
    pub background: Option<AlphaColor<Srgb>>,
    pub color_scheme: ColorScheme,
    /// Whether the fonts installed on the system are available to the document
    pub system_fonts: bool,
}

/// Non-premultiplied RGBA8 pixels in row-major order
pub(crate) struct Rgba {
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// The system's fonts are enumerated once per process: clones of this context share them
/// (and the font files that have been read), while fonts that a document registers with
/// `@font-face` stay private to its clone.
static SYSTEM_FONT_CONTEXT: LazyLock<Mutex<FontContext>> =
    LazyLock::new(|| Mutex::new(new_font_context(true)));

/// The same font context that Blitz creates by default, with or without system fonts.
fn new_font_context(system_fonts: bool) -> FontContext {
    let mut font_ctx = FontContext {
        source_cache: SourceCache::new_shared(),
        collection: Collection::new(CollectionOptions {
            shared: false,
            system_fonts,
        }),
    };
    font_ctx
        .collection
        .register_fonts(Blob::new(Arc::new(blitz_dom::BULLET_FONT) as _), None);
    font_ctx
}

fn font_context(system_fonts: bool) -> FontContext {
    if system_fonts {
        SYSTEM_FONT_CONTEXT.lock().unwrap().clone()
    } else {
        new_font_context(false)
    }
}

fn physical(css_px: f64, scale: f32) -> u32 {
    (css_px * scale as f64).round().max(1.0) as u32
}

pub(crate) fn render(
    html: &str,
    options: &RenderOptions,
    net: Arc<PyNetProvider>,
) -> Result<Rgba, String> {
    let scale = options.scale;
    let width = physical(options.width as f64, scale);
    let viewport_height = physical(options.height.unwrap_or(AUTO_VIEWPORT_HEIGHT) as f64, scale);
    for (name, size) in [("width", width), ("height", viewport_height)] {
        if size > MAX_DIMENSION {
            return Err(format!(
                "{name} * scale is {size}px, which exceeds the maximum of {MAX_DIMENSION}px"
            ));
        }
    }

    let mut document = HtmlDocument::from_html(
        html,
        DocumentConfig {
            base_url: options.base_url.clone(),
            net_provider: Some(net.clone()),
            font_ctx: Some(font_context(options.system_fonts)),
            viewport: Some(Viewport::new(
                width,
                viewport_height,
                scale,
                options.color_scheme,
            )),
            ..Default::default()
        },
    );

    // Requests complete synchronously, but their results are only applied by the next
    // resolve, which may in turn request more.
    for _ in 0..MAX_RESOLVE_PASSES {
        net.take_completed();
        document.resolve_at_time_origin();
        if net.take_completed() == 0 {
            break;
        }
    }

    let height = match options.height {
        Some(_) => viewport_height,
        None => {
            let document_height = document.try_root_element().map_or(0.0, |root| {
                root.final_layout().size.height.max(root.scroll_height())
            });
            let height = physical(document_height as f64, scale);
            if height > MAX_DIMENSION {
                return Err(format!(
                    "the document is {height}px tall at this scale, which exceeds the maximum \
                     of {MAX_DIMENSION}px. Pass an explicit height or a smaller scale"
                ));
            }
            height
        }
    };

    let mut data = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| {
            if let Some(background) = options.background {
                scene.fill(
                    Fill::NonZero,
                    Default::default(),
                    background,
                    Default::default(),
                    &Rect::new(0.0, 0.0, width as f64, height as f64),
                    AntiAliasing::Enabled,
                );
            }
            paint_scene(scene, document.as_mut(), 1.0, width, height, 0, 0);
        },
        width,
        height,
    );
    unpremultiply(&mut data);

    Ok(Rgba {
        data,
        width,
        height,
    })
}

/// The renderer produces premultiplied alpha. PNG (and most consumers of raw pixels) expect
/// straight alpha.
fn unpremultiply(data: &mut [u8]) {
    for pixel in data.as_chunks_mut::<4>().0 {
        let alpha = pixel[3] as u32;
        if alpha != 0 && alpha != 255 {
            for channel in &mut pixel[..3] {
                *channel = ((*channel as u32 * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
}

pub(crate) fn encode_png(
    data: &[u8],
    width: u32,
    height: u32,
    scale: f32,
) -> Result<Vec<u8>, String> {
    // CSS defines 96px to the inch
    let pixels_per_meter = (96.0 * scale as f64 / 0.0254).round() as u32;

    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_pixel_dims(Some(png::PixelDimensions {
        xppu: pixels_per_meter,
        yppu: pixels_per_meter,
        unit: png::Unit::Meter,
    }));
    let mut writer = encoder.write_header().map_err(|err| err.to_string())?;
    writer
        .write_image_data(data)
        .map_err(|err| err.to_string())?;
    writer.finish().map_err(|err| err.to_string())?;
    Ok(out)
}
