# Research: Live Set `.als` Gzip + XML Processing (`liveset/`)

## Primary Sources Checked
- `src/ableton_cli/liveset/document.py` — reads gzip-compressed UTF-8 XML (`gzip.open`) or plain XML fallback; parses with `xml.etree.ElementTree`.
- `src/ableton_cli/liveset/save.py:21,59-70`:
  - Checks `require_new_output` (refuses overwrite, refuses same path as `--path`, checks parent dir exists)
  - Runs `_require_integrity` before writing
  - Emits `<?xml version="1.0" encoding="UTF-8"?>\n` + serialized root XML
  - Writes atomically via temp file in `out.parent` (`.<out.name>.*.tmp`) + `gzip` + `os.replace`
- `src/ableton_cli/liveset/ops/*.py` — mutates XML elements in place (tempo, locators, automation, follow actions, clip audio replacement + `--clamp-markers`).

## Recommendation
- Gzip decompression/compression: `flate2 = "1"` (`GzDecoder` / `GzEncoder`).
- XML DOM for read + in-place mutation + serialization: `xmltree = "0.11"` (or a small mutable tree over `quick-xml = "0.37"`). `roxmltree` is read-only, so mutable ops (`save.py`, `ops/*.py`) need a mutable DOM (`xmltree` or a ~120-line `XmlNode` wrapper over `quick-xml`).
- Atomic save: `tempfile::NamedTempFile::new_in(out.parent())` + `persist_noclobber(out)` (note: check `out.exists()` first to produce the exact `INVALID_ARGUMENT` error message).

## Semantic Traps
- Attribute ordering & self-closing tag formatting: `ElementTree` preserves insertion order of attributes and emits `<Tag Attr="val" />` (note the space before `/>` in Python 3.x vs `xmltree`). Ableton Live accepts standard XML, and `app-cases` should verify `.als` outputs by semantic XML inspection or `--output json` summaries rather than raw `.als.gz` bytes (gzip headers include mtime/OS byte!).
- Floating-point formatting: Python `str(float)` uses shortest round-trip representation (`0.2`, `120.0`), matching Rust's `ryu` / `{}` except integer-valued floats (`120.0` in Python vs `120` in Rust `Display`!). Use a helper `py_float_str(v)` when writing XML attributes or JSON text that expects Python's `.0` suffix on whole floats, and `--float-tolerance 1e-9` for numeric outputs.
- Non-finite floats (`NaN`, `inf`, `-inf`): Python rejects them explicitly in `liveset/ops/` (`test_liveset_nonfinite.py`); preserve `f64::is_finite()` checks everywhere.
