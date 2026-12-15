//! Python bindings for [Blitz](https://github.com/DioxusLabs/blitz): HTML in, image out.

mod net;
mod renderer;

use std::path::PathBuf;
use std::sync::Arc;

use blitz_traits::net::Url;
use blitz_traits::shell::ColorScheme;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyBytes;

use crate::net::PyNetProvider;
use crate::renderer::{RenderOptions, Rgba};

/// A rendered image: non-premultiplied 8-bit RGBA pixels.
#[pyclass(frozen, module = "blitz_render")]
struct Image {
    width: u32,
    height: u32,
    scale: f32,
    data: Py<PyBytes>,
}

#[pymethods]
impl Image {
    /// Width in physical pixels.
    #[getter]
    fn width(&self) -> u32 {
        self.width
    }

    /// Height in physical pixels.
    #[getter]
    fn height(&self) -> u32 {
        self.height
    }

    /// The number of physical pixels per CSS pixel that the image was rendered at.
    #[getter]
    fn scale(&self) -> f32 {
        self.scale
    }

    /// The pixels as `width * height * 4` bytes: RGBA, row by row from the top, with
    /// straight (non-premultiplied) alpha.
    #[getter]
    fn data(&self, py: Python<'_>) -> Py<PyBytes> {
        self.data.clone_ref(py)
    }

    /// Encode the image as a PNG.
    fn to_png<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        let data = self.data.as_bytes(py);
        let png = py
            .detach(|| renderer::encode_png(data, self.width, self.height, self.scale))
            .map_err(PyRuntimeError::new_err)?;
        Ok(PyBytes::new(py, &png))
    }

    /// Encode the image as a PNG and write it to `path`.
    fn save(&self, py: Python<'_>, path: PathBuf) -> PyResult<()> {
        let data = self.data.as_bytes(py);
        py.detach(|| {
            let png = renderer::encode_png(data, self.width, self.height, self.scale)
                .map_err(PyRuntimeError::new_err)?;
            std::fs::write(path, png)?;
            Ok(())
        })
    }

    fn __repr__(&self) -> String {
        format!(
            "<blitz_render.Image width={} height={} scale={}>",
            self.width, self.height, self.scale
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn render_rgba(
    py: Python<'_>,
    html: &str,
    width: u32,
    height: Option<u32>,
    scale: f32,
    base_url: Option<String>,
    fetch: Option<Py<PyAny>>,
    background: Option<&str>,
    color_scheme: &str,
    system_fonts: bool,
) -> PyResult<Rgba> {
    if width == 0 || height == Some(0) {
        return Err(PyValueError::new_err("width and height must be at least 1"));
    }
    if !scale.is_finite() || scale <= 0.0 {
        return Err(PyValueError::new_err("scale must be a positive number"));
    }
    if let Some(base_url) = &base_url {
        Url::parse(base_url)
            .map_err(|err| PyValueError::new_err(format!("invalid base_url: {err}")))?;
    }
    if let Some(fetch) = &fetch
        && !fetch.bind(py).is_callable()
    {
        return Err(PyValueError::new_err("fetch must be callable"));
    }
    let background = background
        .map(|css| {
            color::parse_color(css)
                .map(|color| color.to_alpha_color())
                .map_err(|err| PyValueError::new_err(format!("invalid background color: {err}")))
        })
        .transpose()?;
    let color_scheme = match color_scheme {
        "light" => ColorScheme::Light,
        "dark" => ColorScheme::Dark,
        _ => {
            return Err(PyValueError::new_err(
                "color_scheme must be \"light\" or \"dark\"",
            ));
        }
    };

    let options = RenderOptions {
        width,
        height,
        scale,
        base_url,
        background,
        color_scheme,
        system_fonts,
    };
    let net = Arc::new(PyNetProvider::new(fetch));

    // Layout and painting don't need the interpreter, so other Python threads may run.
    // The fetch callback re-attaches to it for the duration of each call.
    let result = py.detach(|| renderer::render(html, &options, net.clone()));

    if let Some(err) = net.take_error() {
        return Err(err);
    }
    result.map_err(PyValueError::new_err)
}

/// Render an HTML document to an RGBA image.
#[pyfunction]
#[pyo3(signature = (html, *, width=800, height=None, scale=1.0, base_url=None, fetch=None, background=Some("white"), color_scheme="light", system_fonts=true))]
#[allow(clippy::too_many_arguments)]
fn render(
    py: Python<'_>,
    html: &str,
    width: u32,
    height: Option<u32>,
    scale: f32,
    base_url: Option<String>,
    fetch: Option<Py<PyAny>>,
    background: Option<&str>,
    color_scheme: &str,
    system_fonts: bool,
) -> PyResult<Image> {
    let rgba = render_rgba(
        py,
        html,
        width,
        height,
        scale,
        base_url,
        fetch,
        background,
        color_scheme,
        system_fonts,
    )?;
    Ok(Image {
        width: rgba.width,
        height: rgba.height,
        scale,
        data: PyBytes::new(py, &rgba.data).unbind(),
    })
}

/// Render an HTML document to a PNG.
#[pyfunction]
#[pyo3(signature = (html, *, width=800, height=None, scale=1.0, base_url=None, fetch=None, background=Some("white"), color_scheme="light", system_fonts=true))]
#[allow(clippy::too_many_arguments)]
fn render_png<'py>(
    py: Python<'py>,
    html: &str,
    width: u32,
    height: Option<u32>,
    scale: f32,
    base_url: Option<String>,
    fetch: Option<Py<PyAny>>,
    background: Option<&str>,
    color_scheme: &str,
    system_fonts: bool,
) -> PyResult<Bound<'py, PyBytes>> {
    let rgba = render_rgba(
        py,
        html,
        width,
        height,
        scale,
        base_url,
        fetch,
        background,
        color_scheme,
        system_fonts,
    )?;
    let png = py
        .detach(|| renderer::encode_png(&rgba.data, rgba.width, rgba.height, scale))
        .map_err(PyRuntimeError::new_err)?;
    Ok(PyBytes::new(py, &png))
}

#[pymodule(name = "_native")]
fn blitz_render(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<Image>()?;
    module.add_function(wrap_pyfunction!(render, module)?)?;
    module.add_function(wrap_pyfunction!(render_png, module)?)?;
    module.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
