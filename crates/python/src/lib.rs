//! Native half of the `engine3d` Python package.
//!
//! The boundary is JSON text: requests go in as the same JSON the CLI and MCP server take,
//! responses come back as JSON text, and the pure-Python layer (`python/engine3d`) turns
//! them into dicts. That keeps one wire format for every front end, so the same
//! transaction gives the same scene hash everywhere. The GIL is released while the
//! engine works, so Python threads keep running during long renders.

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use pyo3::exceptions::{PyKeyError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use std::path::PathBuf;
use std::sync::Arc;

/// One engine: a set of named scenes (sessions), an artifact store and, if `gpu` is true,
/// a lazily created GPU device shared by all scenes.
#[pyclass(module = "engine3d._native", frozen)]
struct NativeEngine {
    rt: Runtime,
}

#[pymethods]
impl NativeEngine {
    #[new]
    #[pyo3(signature = (out=None, assets=None, gpu=true))]
    fn new(out: Option<PathBuf>, assets: Option<PathBuf>, gpu: bool) -> Self {
        let rt = Runtime::new(Config {
            output_root: out,
            asset_root: assets,
            ..Config::default()
        });
        let rt = if gpu {
            rt.with_renderer(Arc::new(GpuRenderer::new()))
        } else {
            rt
        };
        Self { rt }
    }

    /// Apply one request (JSON text); returns the response as JSON text.
    fn apply_json(&self, py: Python<'_>, request: &str) -> String {
        let resp = py.detach(|| self.rt.apply_json(request));
        serde_json::to_string(&resp).unwrap_or_default()
    }

    /// Artifact bytes and MIME type, or None if it was never made or has been evicted.
    fn artifact<'py>(&self, py: Python<'py>, id: &str) -> Option<(Bound<'py, PyBytes>, String)> {
        self.rt
            .artifact(id)
            .map(|a| (PyBytes::new(py, a.bytes.as_slice()), a.mime))
    }

    fn scenes(&self) -> Vec<String> {
        self.rt.session_names()
    }

    /// Drop a scene and its history. Returns whether it existed.
    fn close(&self, scene: &str) -> bool {
        self.rt.close_session(scene)
    }

    /// The scene's replayable JSON-lines log.
    fn log(&self, scene: &str) -> PyResult<String> {
        if !self.rt.session_names().iter().any(|s| s == scene) {
            return Err(PyKeyError::new_err(format!("no scene '{scene}'")));
        }
        let s = self.rt.session(scene);
        let s = s.lock().map_err(|e| PyValueError::new_err(e.to_string()))?;
        Ok(s.log_jsonl())
    }

    /// Replay a log in a scratch scene; returns (computed hash, recorded hash).
    fn replay(&self, py: Python<'_>, log: &str) -> PyResult<(String, String)> {
        py.detach(|| self.rt.replay(log)).map_err(|e| {
            let code = serde_json::to_string(&e.code).unwrap_or_default();
            PyValueError::new_err(format!("{}: {}", code.trim_matches('"'), e.message))
        })
    }
}

#[pyfunction]
fn request_schema_json() -> String {
    serde_json::to_string(&engine3d_protocol::request_schema()).unwrap_or_default()
}

#[pyfunction]
fn response_schema_json() -> String {
    serde_json::to_string(&engine3d_protocol::response_schema()).unwrap_or_default()
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<NativeEngine>()?;
    m.add_function(wrap_pyfunction!(request_schema_json, m)?)?;
    m.add_function(wrap_pyfunction!(response_schema_json, m)?)?;
    m.add("__version__", engine3d_runtime::ENGINE_VERSION)?;
    m.add("PROTOCOL_VERSION", engine3d_protocol::PROTOCOL_VERSION)?;
    Ok(())
}
