//! Python bindings for [Blitz](https://github.com/DioxusLabs/blitz): HTML in, image out.

mod net;

use std::path::PathBuf;
use std::sync::Arc;

use blitz_render::{ColorScheme, RenderOptions, ResourceFetcher};
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyBytes;

use crate::net::PyFetcher;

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
            .detach(|| blitz_render::encode_png(data, self.width, self.height, self.scale))
            .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
        Ok(PyBytes::new(py, &png))
    }

    /// Encode the image as a PNG and write it to `path`.
    fn save(&self, py: Python<'_>, path: PathBuf) -> PyResult<()> {
        let data = self.data.as_bytes(py);
        py.detach(|| {
            let png = blitz_render::encode_png(data, self.width, self.height, self.scale)
                .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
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
) -> PyResult<blitz_render::Image> {
    if let Some(fetch) = &fetch
        && !fetch.bind(py).is_callable()
    {
        return Err(PyValueError::new_err("fetch must be callable"));
    }
    let background = background
        .map(|css| {
            blitz_render::parse_color(css)
                .map_err(|err| PyValueError::new_err(format!("invalid background {err}")))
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
    let fetcher = fetch.map(|fetch| Arc::new(PyFetcher::new(fetch)));
    let dyn_fetcher = fetcher
        .clone()
        .map(|fetcher| fetcher as Arc<dyn ResourceFetcher>);

    // Layout and painting don't need the interpreter, so other Python threads may run.
    // The fetch callback re-attaches to it for the duration of each call.
    let result = py.detach(|| blitz_render::render(html, &options, dyn_fetcher));

    if let Some(err) = fetcher.and_then(|fetcher| fetcher.take_error()) {
        return Err(err);
    }
    result.map_err(|err| PyValueError::new_err(err.to_string()))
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
        .detach(|| blitz_render::encode_png(&rgba.data, rgba.width, rgba.height, scale))
        .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
    Ok(PyBytes::new(py, &png))
}

#[pymodule(name = "_native")]
fn native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<Image>()?;
    module.add_function(wrap_pyfunction!(render, module)?)?;
    module.add_function(wrap_pyfunction!(render_png, module)?)?;
    module.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
