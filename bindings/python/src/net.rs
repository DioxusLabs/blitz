//! A [`ResourceFetcher`] which calls back into Python.

use std::sync::Mutex;

use blitz_render::ResourceFetcher;
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyByteArray, PyBytes, PyMemoryView, PyString};

pub(crate) struct PyFetcher {
    callback: Py<PyAny>,
    /// The first exception raised by the callback. Once set, no further calls are made.
    error: Mutex<Option<PyErr>>,
}

impl PyFetcher {
    pub(crate) fn new(callback: Py<PyAny>) -> Self {
        Self {
            callback,
            error: Mutex::new(None),
        }
    }

    pub(crate) fn take_error(&self) -> Option<PyErr> {
        self.error.lock().unwrap().take()
    }

    fn call_python(&self, url: &str) -> PyResult<Option<Vec<u8>>> {
        Python::attach(|py| {
            let ret = self.callback.bind(py).call1((url,))?;
            if ret.is_none() {
                Ok(None)
            } else if let Ok(bytes) = ret.cast::<PyBytes>() {
                Ok(Some(bytes.as_bytes().to_vec()))
            } else if let Ok(bytes) = ret.cast::<PyByteArray>() {
                Ok(Some(bytes.to_vec()))
            } else if let Ok(view) = ret.cast::<PyMemoryView>() {
                let bytes = view.call_method0("tobytes")?;
                Ok(Some(bytes.cast::<PyBytes>()?.as_bytes().to_vec()))
            } else if let Ok(string) = ret.cast::<PyString>() {
                Ok(Some(string.to_str()?.as_bytes().to_vec()))
            } else {
                Err(PyTypeError::new_err(format!(
                    "fetch callback must return bytes, bytearray, memoryview, str or None, not {}",
                    ret.get_type().name()?
                )))
            }
        })
    }
}

impl ResourceFetcher for PyFetcher {
    fn fetch(&self, url: &str) -> Result<Vec<u8>, String> {
        if self.error.lock().unwrap().is_some() {
            return Err("fetch callback raised an exception".into());
        }
        // The lock isn't held during the call: the callback may be slow, and rendering
        // can call it from more than one thread.
        match self.call_python(url) {
            Ok(Some(bytes)) => Ok(bytes),
            Ok(None) => Err("fetch callback returned None".into()),
            Err(err) => {
                self.error.lock().unwrap().get_or_insert(err);
                Err("fetch callback raised an exception".into())
            }
        }
    }
}
