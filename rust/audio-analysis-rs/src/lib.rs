//! Python bindings for `src/ableton_cli/audio_analysis/`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

#![allow(clippy::too_many_arguments)]
// Without the module (a front door links the crate as a plain library) nothing calls these.
#![cfg_attr(not(feature = "python-module"), allow(dead_code, unused_imports))]

#[cfg(feature = "python-module")]
use pyo3::prelude::*;

pub mod js;
pub mod port;
#[cfg(feature = "python-module")]
pub mod pyconv;
pub mod pynum;

#[allow(unused_imports)]
use pynum::Num;

#[cfg(feature = "python-module")]
fn error(message: String) -> PyErr {
    use pyo3::exceptions as e;
    const ORIGINAL_PACKAGES: &[&str] = &["ableton_cli"];
    /// `Err("Kind: text")` for a `Kind` the match below does not know: a built-in exception's name or
    /// `package.module.Class`, called with the text. None when it names no `Exception` subclass or the
    /// class cannot be made from the text alone (its constructor takes more arguments).
    fn named_error(kind: &str, text: &str) -> Option<PyErr> {
        Python::attach(|py| {
            // Each dotted part must be a Python identifier, by Python's own rules (`str.isidentifier`).
            let identifier = |part: &str| {
                pyo3::types::PyString::new(py, part)
                    .call_method0("isidentifier")
                    .and_then(|ok| ok.extract::<bool>())
                    .unwrap_or(false)
            };
            if !kind.split('.').all(identifier) {
                return None;
            }
            let (module, name) = kind.rsplit_once('.').unwrap_or(("builtins", kind));
            let target_mod = if module == "builtins" {
                py.import("builtins").ok()?.into_any()
            } else {
                let sys_modules = py.import("sys").ok()?.getattr("modules").ok()?;
                let top = module.split('.').next().unwrap_or(module);
                match sys_modules.get_item(module) {
                    Ok(loaded) => loaded,
                    Err(_) if ORIGINAL_PACKAGES.contains(&top) => {
                        py.import(module).ok()?.into_any()
                    }
                    Err(_) => return None,
                }
            };
            let class = target_mod.getattr(name).ok()?;
            let class = class.cast_into::<pyo3::types::PyType>().ok()?;
            if !class
                .is_subclass_of::<pyo3::exceptions::PyException>()
                .ok()?
            {
                return None;
            }
            let value = class.call1((text,)).ok()?;
            if !value.is_instance(&class).ok()? {
                return None;
            }
            Some(PyErr::from_value(value))
        })
    }
    let (kind, text) = message.split_once(": ").unwrap_or(("", message.as_str()));
    let text = text.to_string();
    match kind {
        "TypeError" => e::PyTypeError::new_err(text),
        "KeyError" => e::PyKeyError::new_err(text),
        "IndexError" => e::PyIndexError::new_err(text),
        "OverflowError" => e::PyOverflowError::new_err(text),
        "ZeroDivisionError" => e::PyZeroDivisionError::new_err(text),
        "AttributeError" => e::PyAttributeError::new_err(text),
        "RuntimeError" => e::PyRuntimeError::new_err(text),
        "NotImplementedError" => e::PyNotImplementedError::new_err(text),
        "LookupError" => e::PyLookupError::new_err(text),
        "ArithmeticError" => e::PyArithmeticError::new_err(text),
        "UnicodeError" => e::PyUnicodeError::new_err(text),
        "ValueError" => e::PyValueError::new_err(text),
        _ => named_error(kind, &text).unwrap_or_else(|| e::PyValueError::new_err(message)),
    }
}

#[cfg(feature = "python-module")]
fn onset_candidates_inner(
    frames: Bound<'_, PyAny>,
    channels: i64,
    sample_width: i64,
    sample_rate: i64,
    bpm: f64,
    window_ms: f64,
    hop_ms: f64,
    smooth_hops: i64,
    local_window_ms: f64,
    threshold_scale: f64,
) -> Result<(f64, Vec<(f64, f64)>), String> {
    let frames: Vec<u8> = crate::pyconv::FromPy::from_py(&frames)?;
    let out = port::onset_candidates(
        frames,
        channels,
        sample_width,
        sample_rate,
        bpm,
        window_ms,
        hop_ms,
        smooth_hops,
        local_window_ms,
        threshold_scale,
    )?;
    Ok(out)
}

#[cfg(feature = "python-module")]
/// `onset_candidates`.
#[pyfunction]
#[pyo3(name = "onset_candidates", signature = (frames, channels, sample_width, sample_rate, bpm, window_ms, hop_ms, smooth_hops, local_window_ms, threshold_scale))]
fn onset_candidates(
    py: Python<'_>,
    frames: Bound<'_, PyAny>,
    channels: i64,
    sample_width: i64,
    sample_rate: i64,
    bpm: f64,
    window_ms: f64,
    hop_ms: f64,
    smooth_hops: i64,
    local_window_ms: f64,
    threshold_scale: f64,
) -> PyResult<Py<PyAny>> {
    onset_candidates_inner(
        frames,
        channels,
        sample_width,
        sample_rate,
        bpm,
        window_ms,
        hop_ms,
        smooth_hops,
        local_window_ms,
        threshold_scale,
    )
    .map_err(error)
    .and_then(|v| crate::pyconv::ToPy::to_py(&v, py))
}

#[cfg(feature = "python-module")]
#[pymodule]
#[pyo3(name = "_native")]
fn native_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(onset_candidates, m)?)?;
    Ok(())
}
