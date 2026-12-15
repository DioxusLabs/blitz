//! A [`NetProvider`] which resolves resources by calling back into Python.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyByteArray, PyBytes, PyMemoryView, PyString};

/// Resolves `data:` URLs itself and every other URL by calling the Python `fetch` callback.
///
/// Requests are completed synchronously, before `fetch` returns, so that the document never
/// has a request in flight between two calls to resolve.
pub(crate) struct PyNetProvider {
    callback: Option<Py<PyAny>>,
    /// The first exception raised by the callback. Once set, no further calls are made.
    error: Mutex<Option<PyErr>>,
    completed: AtomicUsize,
}

impl PyNetProvider {
    pub(crate) fn new(callback: Option<Py<PyAny>>) -> Self {
        Self {
            callback,
            error: Mutex::new(None),
            completed: AtomicUsize::new(0),
        }
    }

    /// The number of requests completed since the last call, resetting the count.
    pub(crate) fn take_completed(&self) -> usize {
        self.completed.swap(0, Ordering::Relaxed)
    }

    pub(crate) fn take_error(&self) -> Option<PyErr> {
        self.error.lock().unwrap().take()
    }

    fn has_error(&self) -> bool {
        self.error.lock().unwrap().is_some()
    }

    fn call_python(&self, callback: &Py<PyAny>, url: &str) -> PyResult<Option<Bytes>> {
        Python::attach(|py| {
            let ret = callback.bind(py).call1((url,))?;
            if ret.is_none() {
                Ok(None)
            } else if let Ok(bytes) = ret.cast::<PyBytes>() {
                Ok(Some(Bytes::copy_from_slice(bytes.as_bytes())))
            } else if let Ok(bytes) = ret.cast::<PyByteArray>() {
                Ok(Some(Bytes::from(bytes.to_vec())))
            } else if let Ok(view) = ret.cast::<PyMemoryView>() {
                let bytes = view.call_method0("tobytes")?;
                let bytes = bytes.cast::<PyBytes>()?;
                Ok(Some(Bytes::copy_from_slice(bytes.as_bytes())))
            } else if let Ok(string) = ret.cast::<PyString>() {
                Ok(Some(Bytes::copy_from_slice(string.to_str()?.as_bytes())))
            } else {
                Err(PyTypeError::new_err(format!(
                    "fetch callback must return bytes, bytearray, memoryview, str or None, not {}",
                    ret.get_type().name()?
                )))
            }
        })
    }
}

impl NetProvider for PyNetProvider {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        self.completed.fetch_add(1, Ordering::Relaxed);
        let url = request.url.to_string();

        if request.url.scheme() == "data" {
            let decoded = data_url::DataUrl::process(&url)
                .map_err(|err| err.to_string())
                .and_then(|data| data.decode_to_vec().map_err(|err| err.to_string()));
            match decoded {
                Ok((bytes, _fragment)) => handler.bytes(url, Bytes::from(bytes)),
                Err(err) => handler.error(url, err),
            }
            return;
        }

        let Some(callback) = &self.callback else {
            handler.error(url, "no fetch callback was provided".into());
            return;
        };
        if self.has_error() {
            handler.error(url, "fetch callback raised an exception".into());
            return;
        }

        // The handler decodes the resource (and may request further ones), so it is
        // called without the lock or the Python interpreter held.
        match self.call_python(callback, &url) {
            Ok(Some(bytes)) => handler.bytes(url, bytes),
            Ok(None) => handler.error(url, "fetch callback returned None".into()),
            Err(err) => {
                self.error.lock().unwrap().get_or_insert(err);
                handler.error(url, "fetch callback raised an exception".into());
            }
        }
    }
}
