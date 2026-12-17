//! List an installed plug-in's parameters by loading its binary (macOS), as in
//! `src/ableton_cli/liveset/plugin_scan.py`.
//!
//! VST3 IDs come from `IEditController`, AU IDs from `kAudioUnitProperty_ParameterList` and
//! VST2 IDs are parameter indices. The plug-in runs inside this process, so stdout points at
//! stderr while it is loaded to keep plug-in logging out of the JSON.

use serde_json::{Map, Value, json};

use crate::errors::{AppError, ExitCode, Stop};

#[derive(Clone, Debug, PartialEq)]
pub struct PluginParameter {
    pub id: i64,
    pub name: String,
    /// Number of choices for an AU indexed or boolean parameter (Live keeps it in an enum slot).
    pub item_count: Option<i64>,
    /// Current value as Live stores it (0-1, or the choice index for enum slots); None for VST3.
    pub value: Option<f64>,
}

impl PluginParameter {
    pub fn to_map(&self) -> Map<String, Value> {
        let mut map = Map::new();
        map.insert("id".into(), json!(self.id));
        map.insert("name".into(), json!(self.name));
        map.insert("item_count".into(), json!(self.item_count));
        map.insert("value".into(), json!(self.value));
        map
    }
}

pub fn load_failed(message: impl Into<String>, details: Map<String, Value>) -> Stop {
    AppError::with_code(
        "PLUGIN_LOAD_FAILED",
        message,
        Some("Check that the plug-in is installed and opens in Live, then retry.".to_string()),
        ExitCode::ExecutionFailed,
        Some(details),
    )
    .into()
}

fn preset_invalid(problem: &str) -> Stop {
    AppError::invalid_argument(
        format!("Invalid plug-in preset: {problem}"),
        "Pass a preset file saved by this plug-in.",
    )
    .into()
}

/// Python's `repr(bytes)` for the short magic tags shown in error messages.
fn bytes_repr(data: &[u8]) -> String {
    let quote = if data.contains(&b'\'') && !data.contains(&b'"') {
        '"'
    } else {
        '\''
    };
    let mut out = format!("b{quote}");
    for &b in data {
        match b {
            b'\\' => out.push_str("\\\\"),
            b'\'' if quote == '\'' => out.push_str("\\'"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            0x20..=0x7e => out.push(b as char),
            _ => out.push_str(&format!("\\x{b:02x}")),
        }
    }
    out.push(quote);
    out
}

fn be_i32(data: &[u8], offset: usize) -> Option<i32> {
    Some(i32::from_be_bytes(
        data.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn le_i32(data: &[u8], offset: usize) -> Option<i32> {
    Some(i32::from_le_bytes(
        data.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn le_i64(data: &[u8], offset: usize) -> Option<i64> {
    Some(i64::from_le_bytes(
        data.get(offset..offset + 8)?.try_into().ok()?,
    ))
}

// ---- VST2 preset files -------------------------------------------------------

/// What a VST2 preset load exports: Live's `FBCh` bank chunk, `FPCh` program chunk or a 28-byte
/// program name followed by little-endian parameter values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vst2Export {
    BankChunk,
    ProgramChunk,
    Params,
}

/// The parts of an `.fxp`/`.fxb` file a VST2 plug-in loads.
#[derive(Clone, Debug, PartialEq)]
pub struct Vst2Preset {
    pub unique_id: i64,
    pub name: String,
    pub chunk: Option<Vec<u8>>,
    pub bank: bool,
    pub values: Option<Vec<f64>>,
}

/// Parse a VST2 program (`.fxp`) or bank (`.fxb`) file; all fields are big-endian.
pub fn parse_fxp(data: &[u8]) -> Result<Vst2Preset, Stop> {
    parse_fxp_inner(data, true)
}

fn parse_fxp_inner(data: &[u8], allow_bank: bool) -> Result<Vst2Preset, Stop> {
    if data.len() < 60 || &data[..4] != b"CcnK" {
        return Err(preset_invalid("not a VST2 preset (missing CcnK header)"));
    }
    let magic = &data[8..12];
    let unique_id = i64::from(be_i32(data, 16).unwrap_or(0));
    let count = be_i32(data, 24).unwrap_or(0);
    let name_of = |bytes: &[u8]| -> String {
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        bytes[..end].iter().map(|&b| b as char).collect()
    };
    let preset = |name: String, chunk, bank, values| Vst2Preset {
        unique_id,
        name,
        chunk,
        bank,
        values,
    };
    match magic {
        b"FxCk" => Ok(preset(
            name_of(&data[28..56]),
            None,
            false,
            Some(floats(data, 56, count)?),
        )),
        b"FPCh" => Ok(preset(
            name_of(&data[28..56]),
            Some(sized(data, 56)?),
            false,
            None,
        )),
        b"FBCh" if allow_bank => Ok(preset(String::new(), Some(sized(data, 156)?), true, None)),
        b"FxBk" if allow_bank => {
            // A bank of programs: load its first program, which is a program chunk or values.
            let program = parse_fxp_inner(data.get(156..).unwrap_or(&[]), false)?;
            Ok(preset(program.name, program.chunk, false, program.values))
        }
        _ => Err(preset_invalid(&format!(
            "unsupported VST2 preset type {}",
            bytes_repr(magic)
        ))),
    }
}

fn floats(data: &[u8], offset: usize, count: i32) -> Result<Vec<f64>, Stop> {
    let short = || preset_invalid("the preset is shorter than its parameter count");
    let count = usize::try_from(count).map_err(|_| short())?;
    let bytes = data
        .get(offset..offset.saturating_add(4 * count))
        .ok_or_else(short)?;
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&c| f64::from(f32::from_be_bytes(c)))
        .collect())
}

fn sized(data: &[u8], offset: usize) -> Result<Vec<u8>, Stop> {
    let short = || preset_invalid("the preset chunk is shorter than its size");
    let size = usize::try_from(be_i32(data, offset).ok_or_else(short)?).map_err(|_| short())?;
    Ok(data
        .get(offset + 4..offset + 4 + size)
        .ok_or_else(short)?
        .to_vec())
}

// ---- VST3 preset files -------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Vst3Preset {
    pub class_id: Vec<u8>,
    pub component: Vec<u8>,
    pub controller: Option<Vec<u8>>,
}

/// Python's `bytes.fromhex`: hex digit pairs, with ASCII whitespace allowed between pairs.
pub(crate) fn hex_decode(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut i = 0;
    while i < bytes.len() {
        if matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
            i += 1;
            continue;
        }
        let pair = bytes.get(i..i + 2)?;
        if !pair.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        out.push(u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?);
        i += 2;
    }
    Some(out)
}

/// Parse a `.vstpreset`: header, class ID, then a chunk list with `Comp`/`Cont`.
pub fn parse_vstpreset(data: &[u8]) -> Result<Vst3Preset, Stop> {
    if data.len() < 48 || &data[..4] != b"VST3" {
        return Err(preset_invalid("not a VST3 preset (missing VST3 header)"));
    }
    let class_id = std::str::from_utf8(&data[8..40])
        .ok()
        .and_then(hex_decode)
        .ok_or_else(|| preset_invalid("the class ID is not hex"))?;
    let list = le_i64(data, 40)
        .and_then(|offset| usize::try_from(offset).ok())
        .filter(|&list| list >= 48 && list.checked_add(8).is_some_and(|end| end <= data.len()))
        .filter(|&list| &data[list..list + 4] == b"List")
        .ok_or_else(|| preset_invalid("missing chunk list"))?;
    let truncated = || preset_invalid("the chunk list is truncated");
    let count = le_i32(data, list + 4)
        .and_then(|count| usize::try_from(count).ok())
        .filter(|&count| {
            count
                .checked_mul(20)
                .and_then(|size| size.checked_add(list + 8))
                .is_some_and(|end| end <= data.len())
        })
        .ok_or_else(truncated)?;
    let mut component = None;
    let mut controller = None;
    for index in 0..count {
        let entry = list + 8 + 20 * index;
        let id = &data[entry..entry + 4];
        if id != b"Comp" && id != b"Cont" {
            continue;
        }
        let range = le_i64(data, entry + 4)
            .and_then(|offset| usize::try_from(offset).ok())
            .zip(le_i64(data, entry + 12).and_then(|size| usize::try_from(size).ok()))
            .and_then(|(offset, size)| Some(offset..offset.checked_add(size)?))
            .filter(|range| range.end <= data.len())
            .ok_or_else(|| preset_invalid("a chunk lies outside the file"))?;
        let chunk = Some(data[range].to_vec());
        if id == b"Comp" {
            component = chunk;
        } else {
            controller = chunk;
        }
    }
    let component = component.ok_or_else(|| preset_invalid("the preset has no component state"))?;
    Ok(Vst3Preset {
        class_id,
        component,
        controller,
    })
}

// ---- Loading plug-ins ----------------------------------------------------------

/// A `.vstpreset` with a `Comp` chunk, an optional `Cont` chunk and a dummy entry.
#[cfg(test)]
pub(crate) fn vstpreset_bytes(class_hex: &str, comp: &[u8], cont: Option<&[u8]>) -> Vec<u8> {
    let mut data = b"VST3".to_vec();
    data.extend(1i32.to_le_bytes());
    data.extend(class_hex.as_bytes());
    data.extend(0i64.to_le_bytes());
    let mut entries = vec![(*b"Comp", data.len() as i64, comp.len() as i64)];
    data.extend(comp);
    if let Some(cont) = cont {
        entries.push((*b"Cont", data.len() as i64, cont.len() as i64));
        data.extend(cont);
    }
    entries.push((*b"Info", i64::MAX, i64::MAX));
    let list_offset = data.len() as i64;
    data[40..48].copy_from_slice(&list_offset.to_le_bytes());
    data.extend(b"List");
    data.extend((entries.len() as i32).to_le_bytes());
    for (id, offset, size) in entries {
        data.extend(id);
        data.extend(offset.to_le_bytes());
        data.extend(size.to_le_bytes());
    }
    data
}

/// Plug-ins load through macOS frameworks only.
pub fn require_macos() -> Result<(), Stop> {
    if cfg!(target_os = "macos") {
        return Ok(());
    }
    Err(AppError::with_code(
        "UNSUPPORTED_OS",
        "Listing plug-in parameters needs macOS",
        Some("Run this command on the Mac where Live and the plug-in are installed.".to_string()),
        ExitCode::ExecutionFailed,
        None,
    )
    .into())
}

#[cfg(not(target_os = "macos"))]
pub fn scan_vst3(_module: &str, _class_id: &[u8; 16]) -> Result<Vec<PluginParameter>, Stop> {
    require_macos().map(|()| Vec::new())
}

#[cfg(not(target_os = "macos"))]
pub fn scan_vst2(
    _module: &str,
    _unique_id: i64,
    _preset: Option<&Vst2Preset>,
    _export: Option<Vst2Export>,
) -> Result<(Vec<PluginParameter>, Option<Vec<u8>>), Stop> {
    require_macos().map(|()| (Vec::new(), None))
}

#[cfg(not(target_os = "macos"))]
pub fn scan_au(
    _component: (u32, u32, u32),
    _class_info: Option<&[u8]>,
    _export: bool,
) -> Result<(Vec<PluginParameter>, Option<Vec<u8>>), Stop> {
    require_macos().map(|()| (Vec::new(), None))
}

#[cfg(not(target_os = "macos"))]
pub fn au_preset_codes(_data: &[u8]) -> Result<[Option<i64>; 3], String> {
    Err("needs macOS".to_string())
}

#[cfg(target_os = "macos")]
pub use macos::{au_preset_codes, scan_au, scan_vst2, scan_vst3};

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::{CStr, CString, c_char, c_void};
    use std::io::Write;
    use std::sync::atomic::{AtomicI64, Ordering};

    use serde_json::{Map, Value, json};

    use super::{PluginParameter, Vst2Export, Vst2Preset, load_failed};
    use crate::errors::Stop;

    type Ref = *const c_void;
    const UTF8: u32 = 0x0800_0100;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFURLCreateFromFileSystemRepresentation(
            a: Ref,
            p: *const u8,
            n: isize,
            dir: bool,
        ) -> Ref;
        fn CFBundleCreate(a: Ref, url: Ref) -> Ref;
        fn CFBundleLoadExecutable(bundle: Ref) -> bool;
        fn CFBundleGetFunctionPointerForName(bundle: Ref, name: Ref) -> *mut c_void;
        fn CFStringCreateWithCString(a: Ref, s: *const c_char, enc: u32) -> Ref;
        fn CFStringGetCString(s: Ref, buf: *mut c_char, n: std::ffi::c_long, enc: u32) -> bool;
        fn CFRelease(r: Ref);
        fn CFDataCreate(a: Ref, bytes: *const u8, n: isize) -> Ref;
        fn CFDataGetLength(d: Ref) -> isize;
        fn CFDataGetBytePtr(d: Ref) -> *const u8;
        fn CFPropertyListCreateWithData(
            a: Ref,
            d: Ref,
            opt: usize,
            fmt: *mut isize,
            err: *mut Ref,
        ) -> Ref;
        fn CFPropertyListCreateData(a: Ref, p: Ref, fmt: isize, opt: usize, err: *mut Ref) -> Ref;
        fn CFGetTypeID(r: Ref) -> usize;
        fn CFDictionaryGetTypeID() -> usize;
        fn CFDictionaryGetValue(d: Ref, key: Ref) -> Ref;
        fn CFNumberGetTypeID() -> usize;
        fn CFNumberGetValue(n: Ref, kind: isize, out: *mut c_void) -> bool;
    }

    #[link(name = "AudioToolbox", kind = "framework")]
    unsafe extern "C" {
        fn AudioComponentFindNext(c: Ref, desc: *const ComponentDescription) -> Ref;
        fn AudioComponentInstanceNew(c: Ref, out: *mut Ref) -> i32;
        fn AudioComponentInstanceDispose(i: Ref) -> i32;
        fn AudioUnitGetPropertyInfo(
            i: Ref,
            id: u32,
            scope: u32,
            el: u32,
            size: *mut u32,
            w: *mut u8,
        ) -> i32;
        fn AudioUnitGetProperty(
            i: Ref,
            id: u32,
            scope: u32,
            el: u32,
            data: *mut c_void,
            size: *mut u32,
        ) -> i32;
        fn AudioUnitSetProperty(
            i: Ref,
            id: u32,
            scope: u32,
            el: u32,
            data: *const c_void,
            size: u32,
        ) -> i32;
        fn AudioUnitGetParameter(i: Ref, id: u32, scope: u32, el: u32, out: *mut f32) -> i32;
    }

    unsafe extern "C" {
        fn dup(fd: i32) -> i32;
        fn dup2(from: i32, to: i32) -> i32;
        fn close(fd: i32) -> i32;
        fn fflush(stream: *mut c_void) -> i32;
    }

    /// Points fd 1 at stderr until dropped, so plug-in logging stays out of the JSON.
    struct StdoutToStderr(i32);

    impl StdoutToStderr {
        fn new() -> Self {
            let _ = std::io::stdout().flush();
            // SAFETY: plain fd duplication on the process's own descriptors.
            unsafe {
                let saved = dup(1);
                if saved >= 0 {
                    dup2(2, 1);
                }
                Self(saved)
            }
        }
    }

    impl Drop for StdoutToStderr {
        fn drop(&mut self) {
            // SAFETY: flush C stdio buffers the plug-in filled, then restore the saved fd 1.
            unsafe {
                fflush(std::ptr::null_mut());
                if self.0 >= 0 {
                    dup2(self.0, 1);
                    close(self.0);
                }
            }
        }
    }

    fn details(pairs: &[(&str, String)]) -> Map<String, Value> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), json!(v)))
            .collect()
    }

    fn file_name(module: &str) -> &str {
        module.rsplit('/').find(|s| !s.is_empty()).unwrap_or(module)
    }

    fn cf_string(text: &str) -> Ref {
        let c = CString::new(text).unwrap_or_default();
        // SAFETY: c is a valid NUL-terminated string for the call.
        unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), UTF8) }
    }

    fn cf_to_string(s: Ref) -> String {
        let mut buf = [0 as c_char; 1024];
        // SAFETY: buf has the length passed; s is a CFString from the AU.
        if s.is_null() || !unsafe { CFStringGetCString(s, buf.as_mut_ptr(), 1024, UTF8) } {
            return String::new();
        }
        // SAFETY: CFStringGetCString wrote a NUL-terminated string.
        unsafe { CStr::from_ptr(buf.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    }

    fn load_bundle(module: &str) -> Result<Ref, Stop> {
        let failed = || {
            load_failed(
                format!("Could not load plug-in bundle {module}"),
                details(&[("path", module.to_string())]),
            )
        };
        // SAFETY: CoreFoundation calls with valid pointers; the bundle is kept loaded on purpose.
        unsafe {
            let url = CFURLCreateFromFileSystemRepresentation(
                std::ptr::null(),
                module.as_ptr(),
                module.len() as isize,
                true,
            );
            if url.is_null() {
                return Err(failed());
            }
            let bundle = CFBundleCreate(std::ptr::null(), url);
            CFRelease(url);
            if bundle.is_null() {
                return Err(failed());
            }
            if !CFBundleLoadExecutable(bundle) {
                CFRelease(bundle);
                return Err(failed());
            }
            Ok(bundle)
        }
    }

    fn symbol(bundle: Ref, name: &str) -> *mut c_void {
        let s = cf_string(name);
        // SAFETY: bundle is a loaded CFBundle; s is released after the lookup.
        unsafe {
            let p = CFBundleGetFunctionPointerForName(bundle, s);
            CFRelease(s);
            p
        }
    }

    // ---- VST3 --------------------------------------------------------------

    const K_CAN_AUTOMATE: i32 = 1;
    const K_SKIP: i32 = (1 << 1) | (1 << 4) | (1 << 15) | (1 << 16);

    const fn iid(words: [u32; 4]) -> [u8; 16] {
        let mut out = [0u8; 16];
        let mut i = 0;
        while i < 4 {
            let b = words[i].to_be_bytes();
            out[4 * i] = b[0];
            out[4 * i + 1] = b[1];
            out[4 * i + 2] = b[2];
            out[4 * i + 3] = b[3];
            i += 1;
        }
        out
    }

    const FUNKNOWN: [u8; 16] = iid([0, 0, 0xC000_0000, 0x46]);
    const ICOMPONENT: [u8; 16] = iid([0xE831_FF31, 0xF2D5_4301, 0x928E_BBEE, 0x2569_7802]);
    const IEDITCONTROLLER: [u8; 16] = iid([0xDCD7_BBE3, 0x7742_448D, 0xA874_AACC, 0x979C_759E]);
    const IHOSTAPPLICATION: [u8; 16] = iid([0x58E5_95CC, 0xDB2D_4969, 0x8B6A_AF8C, 0x36A6_64E5]);
    const ICONNECTIONPOINT: [u8; 16] = iid([0x70A4_156F, 0x6E6E_4026, 0x9891_48BF, 0xAA60_D8D1]);

    #[repr(C)]
    struct ParameterInfo {
        id: u32,
        title: [u16; 128],
        short_title: [u16; 128],
        units: [u16; 128],
        step_count: i32,
        default_normalized: f64,
        unit_id: i32,
        flags: i32,
    }

    /// Entry `index` of a COM object's vtable, cast to the function type `F`.
    unsafe fn method<F: Copy>(obj: *mut c_void, index: usize) -> F {
        // SAFETY (caller): obj is a live COM object whose vtable has `index` of type F.
        unsafe {
            let vtable = *(obj as *const *const *const c_void);
            std::mem::transmute_copy(&*vtable.add(index))
        }
    }

    type QueryFn = unsafe extern "C" fn(*mut c_void, *const u8, *mut *mut c_void) -> i32;
    type RefFn = unsafe extern "C" fn(*mut c_void) -> u32;
    type InitFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32;
    type TermFn = unsafe extern "C" fn(*mut c_void) -> i32;
    type CreateFn =
        unsafe extern "C" fn(*mut c_void, *const u8, *const u8, *mut *mut c_void) -> i32;
    type ControllerCidFn = unsafe extern "C" fn(*mut c_void, *mut u8) -> i32;
    type CountFn = unsafe extern "C" fn(*mut c_void) -> i32;
    type InfoFn = unsafe extern "C" fn(*mut c_void, i32, *mut ParameterInfo) -> i32;

    // A minimal IHostApplication; some plug-ins refuse a null host context.
    unsafe extern "C" fn host_query(
        this: *mut c_void,
        iid: *const u8,
        out: *mut *mut c_void,
    ) -> i32 {
        if out.is_null() {
            return 1;
        }
        // SAFETY: out is non-null; a non-null iid points at a 16-byte IID.
        unsafe {
            if !iid.is_null() {
                let wanted = std::slice::from_raw_parts(iid, 16);
                if wanted == FUNKNOWN || wanted == IHOSTAPPLICATION {
                    *out = this;
                    return 0;
                }
            }
            *out = std::ptr::null_mut();
        }
        1
    }
    unsafe extern "C" fn host_ref(_this: *mut c_void) -> u32 {
        1
    }
    unsafe extern "C" fn host_name(_this: *mut c_void, out: *mut u16) -> i32 {
        if out.is_null() {
            return 1;
        }
        for (i, ch) in "ableton-cli\0".encode_utf16().enumerate() {
            // SAFETY: String128 out buffer holds 128 UTF-16 units.
            unsafe { *out.add(i) = ch };
        }
        0
    }
    unsafe extern "C" fn host_create(
        _this: *mut c_void,
        _cid: *const u8,
        _iid: *const u8,
        out: *mut *mut c_void,
    ) -> i32 {
        // shortcut: no IMessage/IAttributeList, so connected plug-ins cannot send messages; implement them if one crashes on a null allocateMessage().
        if !out.is_null() {
            // SAFETY: out is non-null.
            unsafe { *out = std::ptr::null_mut() };
        }
        1
    }

    #[repr(C)]
    struct HostVtable([*const c_void; 5]);
    // SAFETY: the table holds immutable function pointers.
    unsafe impl Sync for HostVtable {}
    #[repr(C)]
    struct HostObject(*const HostVtable);
    // SAFETY: the object only points at the immutable static vtable.
    unsafe impl Sync for HostObject {}

    static HOST_VTABLE: HostVtable = HostVtable([
        host_query as *const c_void,
        host_ref as *const c_void,
        host_ref as *const c_void,
        host_name as *const c_void,
        host_create as *const c_void,
    ]);
    static HOST: HostObject = HostObject(&HOST_VTABLE);

    fn utf16(units: &[u16]) -> String {
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        String::from_utf16_lossy(&units[..end])
    }

    type ConnectFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32;

    /// Connects a component and its separate controller as hosts do; some list parameters only then.
    unsafe fn connect(comp: *mut c_void, controller: *mut c_void) -> Vec<*mut c_void> {
        // SAFETY (caller): comp and controller are initialized VST3 objects.
        unsafe {
            let mut points = Vec::new();
            for obj in [comp, controller] {
                let mut point: *mut c_void = std::ptr::null_mut();
                if method::<QueryFn>(obj, 0)(obj, ICONNECTIONPOINT.as_ptr(), &mut point) == 0
                    && !point.is_null()
                {
                    points.push(point);
                }
            }
            if points.len() != 2 {
                disconnect(&points, false);
                return Vec::new();
            }
            method::<ConnectFn>(points[0], 3)(points[0], points[1]);
            method::<ConnectFn>(points[1], 3)(points[1], points[0]);
            points
        }
    }

    unsafe fn disconnect(points: &[*mut c_void], connected: bool) {
        // SAFETY (caller): points are IConnectionPoint references from `connect`.
        unsafe {
            for (point, other) in points.iter().zip(points.iter().rev()) {
                if connected {
                    method::<ConnectFn>(*point, 4)(*point, *other);
                }
                method::<RefFn>(*point, 2)(*point);
            }
        }
    }

    unsafe fn vst3_parameters(controller: *mut c_void) -> Vec<PluginParameter> {
        // SAFETY (caller): controller is an initialized IEditController.
        unsafe {
            let count = method::<CountFn>(controller, 8)(controller);
            let get_info = method::<InfoFn>(controller, 9);
            let mut parameters = Vec::new();
            for index in 0..count {
                let mut info: ParameterInfo = std::mem::zeroed();
                if get_info(controller, index, &mut info) != 0 {
                    continue;
                }
                if info.flags & K_CAN_AUTOMATE == 0 || info.flags & K_SKIP != 0 {
                    continue;
                }
                parameters.push(PluginParameter {
                    id: i64::from(info.id),
                    name: utf16(&info.title),
                    item_count: None,
                    value: None,
                });
            }
            parameters
        }
    }

    /// Automatable parameters of the VST3 class `class_id` in `module`.
    pub fn scan_vst3(module: &str, class_id: &[u8; 16]) -> Result<Vec<PluginParameter>, Stop> {
        let name = file_name(module);
        let path_details = || details(&[("path", module.to_string())]);
        let _redirect = StdoutToStderr::new();
        let bundle = load_bundle(module)?;
        let entry = symbol(bundle, "bundleEntry");
        // SAFETY: VST3 module entry points and COM calls follow the VST3 SDK ABI.
        unsafe {
            if !entry.is_null() {
                let f: unsafe extern "C" fn(Ref) -> bool = std::mem::transmute(entry);
                if !f(bundle) {
                    return Err(load_failed(
                        format!("{name}: bundleEntry failed"),
                        path_details(),
                    ));
                }
            }
            let get_factory = symbol(bundle, "GetPluginFactory");
            if get_factory.is_null() {
                return Err(load_failed(
                    format!("{name} is not a VST3 module"),
                    path_details(),
                ));
            }
            let get_factory: unsafe extern "C" fn() -> *mut c_void =
                std::mem::transmute(get_factory);
            let factory = get_factory();
            if factory.is_null() {
                return Err(load_failed(
                    format!("{name}: GetPluginFactory returned nothing"),
                    path_details(),
                ));
            }
            let result = factory_parameters(module, factory, class_id);
            method::<RefFn>(factory, 2)(factory);
            result
        }
    }

    unsafe fn factory_parameters(
        module: &str,
        factory: *mut c_void,
        class_id: &[u8; 16],
    ) -> Result<Vec<PluginParameter>, Stop> {
        let name = file_name(module);
        // SAFETY (caller): factory is a live IPluginFactory.
        unsafe {
            let host = &HOST as *const HostObject as *mut c_void;
            let create = method::<CreateFn>(factory, 6);
            let mut comp: *mut c_void = std::ptr::null_mut();
            if create(factory, class_id.as_ptr(), ICOMPONENT.as_ptr(), &mut comp) != 0
                || comp.is_null()
            {
                let hexed: String = class_id.iter().map(|b| format!("{b:02x}")).collect();
                return Err(load_failed(
                    format!("{name} has no VST3 class {hexed}"),
                    details(&[("path", module.to_string()), ("class_id", hexed)]),
                ));
            }
            method::<InitFn>(comp, 3)(comp, host);
            let result = component_parameters(module, factory, comp, host);
            method::<TermFn>(comp, 4)(comp);
            method::<RefFn>(comp, 2)(comp);
            result
        }
    }

    unsafe fn component_parameters(
        module: &str,
        factory: *mut c_void,
        comp: *mut c_void,
        host: *mut c_void,
    ) -> Result<Vec<PluginParameter>, Stop> {
        // SAFETY (caller): comp is an initialized IComponent made by factory.
        unsafe {
            let create = method::<CreateFn>(factory, 6);
            let mut controller_cid = [0u8; 16];
            let mut controller: *mut c_void = std::ptr::null_mut();
            let separate = method::<ControllerCidFn>(comp, 5)(comp, controller_cid.as_mut_ptr())
                == 0
                && controller_cid.iter().any(|&b| b != 0)
                && create(
                    factory,
                    controller_cid.as_ptr(),
                    IEDITCONTROLLER.as_ptr(),
                    &mut controller,
                ) == 0
                && !controller.is_null();
            let mut points = Vec::new();
            if separate {
                method::<InitFn>(controller, 3)(controller, host);
                points = connect(comp, controller);
            } else {
                controller = std::ptr::null_mut();
                if method::<QueryFn>(comp, 0)(comp, IEDITCONTROLLER.as_ptr(), &mut controller) != 0
                    || controller.is_null()
                {
                    return Err(load_failed(
                        format!("{} has no edit controller", file_name(module)),
                        details(&[("path", module.to_string())]),
                    ));
                }
            }
            let parameters = vst3_parameters(controller);
            disconnect(&points, true);
            if separate {
                method::<TermFn>(controller, 4)(controller);
            }
            method::<RefFn>(controller, 2)(controller);
            Ok(parameters)
        }
    }

    // ---- Audio Unit --------------------------------------------------------

    const K_PARAMETER_LIST: u32 = 3;
    const K_PARAMETER_INFO: u32 = 4;
    const K_CLASS_INFO: u32 = 0;
    const XML_PLIST_FORMAT: isize = 100;
    const K_HAS_CF_NAME: u32 = 1 << 27;
    const K_CF_NAME_RELEASE: u32 = 1 << 4;
    const K_IS_WRITABLE: u32 = 1 << 31;
    const K_UNIT_INDEXED: u32 = 1;
    const K_UNIT_BOOLEAN: u32 = 2;
    const K_UNIT_CUSTOM: u32 = 26;

    #[repr(C)]
    struct ComponentDescription {
        kind: u32,
        subtype: u32,
        manufacturer: u32,
        flags: u32,
        flags_mask: u32,
    }

    #[repr(C)]
    struct AuParameterInfo {
        name: [u8; 52],
        unit_name: Ref,
        clump_id: u32,
        cf_name: Ref,
        unit: u32,
        min_value: f32,
        max_value: f32,
        default_value: f32,
        flags: u32,
    }

    fn au_item_count(info: &AuParameterInfo) -> Option<i64> {
        match info.unit {
            K_UNIT_BOOLEAN => Some(2),
            // `as` saturates and maps NaN to 0; a bad range still leaves one choice.
            K_UNIT_INDEXED => Some(
                (info.max_value as i64)
                    .saturating_sub(info.min_value as i64)
                    .saturating_add(1)
                    .max(1),
            ),
            _ => None,
        }
    }

    fn au_value(info: &AuParameterInfo, raw: f32, item_count: Option<i64>) -> Option<f64> {
        let (raw, min, max) = (
            f64::from(raw),
            f64::from(info.min_value),
            f64::from(info.max_value),
        );
        let value = if item_count.is_some() {
            // + 0.0 turns -0.0 into 0.0 like Python's float(round(x)).
            (raw - min).round_ties_even() + 0.0
        } else if max - min != 0.0 {
            (raw - min) / (max - min)
        } else {
            0.0
        };
        value.is_finite().then_some(value)
    }

    /// The `type`, `subtype` and `manufacturer` integers of an `.aupreset` property list.
    pub fn au_preset_codes(data: &[u8]) -> Result<[Option<i64>; 3], String> {
        // SAFETY: CoreFoundation property-list parsing of an owned buffer; refs released below.
        unsafe {
            let cf_data = CFDataCreate(std::ptr::null(), data.as_ptr(), data.len() as isize);
            if cf_data.is_null() {
                return Err("the file is not a property list".to_string());
            }
            let plist = CFPropertyListCreateWithData(
                std::ptr::null(),
                cf_data,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            CFRelease(cf_data);
            if plist.is_null() {
                return Err("the file is not a property list".to_string());
            }
            let mut codes = [None; 3];
            if CFGetTypeID(plist) == CFDictionaryGetTypeID() {
                for (slot, key) in codes.iter_mut().zip(["type", "subtype", "manufacturer"]) {
                    let k = cf_string(key);
                    let value = CFDictionaryGetValue(plist, k);
                    CFRelease(k);
                    let mut out: i64 = 0;
                    // kCFNumberSInt64Type
                    if !value.is_null()
                        && CFGetTypeID(value) == CFNumberGetTypeID()
                        && CFNumberGetValue(value, 4, (&mut out as *mut i64).cast())
                    {
                        *slot = Some(out);
                    }
                }
            }
            CFRelease(plist);
            Ok(codes)
        }
    }

    unsafe fn restore_au_state(instance: Ref, class_info: &[u8]) -> Result<(), Stop> {
        // SAFETY (caller): instance is an open Audio Unit.
        unsafe {
            let data = CFDataCreate(
                std::ptr::null(),
                class_info.as_ptr(),
                class_info.len() as isize,
            );
            let plist = if data.is_null() {
                std::ptr::null()
            } else {
                CFPropertyListCreateWithData(
                    std::ptr::null(),
                    data,
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            let result = if plist.is_null() {
                Err(load_failed(
                    "The Audio Unit state saved in the set is not a property list",
                    Map::new(),
                ))
            } else {
                let holder = plist;
                let status = AudioUnitSetProperty(
                    instance,
                    K_CLASS_INFO,
                    0,
                    0,
                    (&holder as *const Ref).cast(),
                    std::mem::size_of::<Ref>() as u32,
                );
                if status != 0 {
                    Err(load_failed(
                        format!("The Audio Unit rejected the state saved in the set ({status})"),
                        Map::new(),
                    ))
                } else {
                    Ok(())
                }
            };
            for r in [plist, data] {
                if !r.is_null() {
                    CFRelease(r);
                }
            }
            result
        }
    }

    unsafe fn au_class_info_xml(instance: Ref) -> Result<Vec<u8>, Stop> {
        // SAFETY (caller): instance is an open Audio Unit.
        unsafe {
            let mut holder: Ref = std::ptr::null();
            let mut size = std::mem::size_of::<Ref>() as u32;
            if AudioUnitGetProperty(
                instance,
                K_CLASS_INFO,
                0,
                0,
                (&mut holder as *mut Ref).cast(),
                &mut size,
            ) != 0
            {
                return Err(load_failed(
                    "The Audio Unit did not return its state",
                    Map::new(),
                ));
            }
            if holder.is_null() {
                return Err(load_failed(
                    "The Audio Unit did not return its state",
                    Map::new(),
                ));
            }
            let data = CFPropertyListCreateData(
                std::ptr::null(),
                holder,
                XML_PLIST_FORMAT,
                0,
                std::ptr::null_mut(),
            );
            CFRelease(holder);
            if data.is_null() {
                return Err(load_failed(
                    "The Audio Unit state could not be written as a property list",
                    Map::new(),
                ));
            }
            let (len, ptr) = (CFDataGetLength(data), CFDataGetBytePtr(data));
            let bytes = if len > 0 && !ptr.is_null() {
                std::slice::from_raw_parts(ptr, len as usize).to_vec()
            } else {
                Vec::new()
            };
            CFRelease(data);
            Ok(bytes)
        }
    }

    fn four_cc(code: u32) -> String {
        code.to_be_bytes().iter().map(|&b| b as char).collect()
    }

    /// Writable global-scope parameters of an Audio Unit, after restoring `class_info` if given;
    /// with `export` also the state Live stores (an XML property list).
    pub fn scan_au(
        component: (u32, u32, u32),
        class_info: Option<&[u8]>,
        export: bool,
    ) -> Result<(Vec<PluginParameter>, Option<Vec<u8>>), Stop> {
        let (kind, subtype, manufacturer) = component;
        let label = format!(
            "{}/{}/{}",
            four_cc(kind),
            four_cc(subtype),
            four_cc(manufacturer)
        );
        let label_details = || details(&[("component", label.clone())]);
        let description = ComponentDescription {
            kind,
            subtype,
            manufacturer,
            flags: 0,
            flags_mask: 0,
        };
        let _redirect = StdoutToStderr::new();
        // SAFETY: AudioToolbox calls with valid descriptors and buffers; the instance is disposed.
        unsafe {
            let found = AudioComponentFindNext(std::ptr::null(), &description);
            if found.is_null() {
                return Err(load_failed(
                    format!("Audio Unit {label} is not installed"),
                    label_details(),
                ));
            }
            let mut instance: Ref = std::ptr::null();
            if AudioComponentInstanceNew(found, &mut instance) != 0 || instance.is_null() {
                return Err(load_failed(
                    format!("Could not open Audio Unit {label}"),
                    label_details(),
                ));
            }
            let result = au_session(instance, class_info, export);
            AudioComponentInstanceDispose(instance);
            result
        }
    }

    unsafe fn au_session(
        instance: Ref,
        class_info: Option<&[u8]>,
        export: bool,
    ) -> Result<(Vec<PluginParameter>, Option<Vec<u8>>), Stop> {
        // SAFETY (caller): instance is an open Audio Unit.
        unsafe {
            if let Some(info) = class_info {
                restore_au_state(instance, info)?;
            }
            let state = if export {
                Some(au_class_info_xml(instance)?)
            } else {
                None
            };
            let mut size: u32 = 0;
            let status = AudioUnitGetPropertyInfo(
                instance,
                K_PARAMETER_LIST,
                0,
                0,
                &mut size,
                std::ptr::null_mut(),
            );
            if status != 0 || size == 0 {
                return Ok((Vec::new(), state));
            }
            let mut ids = vec![0u32; size as usize / 4];
            size = (ids.len() * 4) as u32;
            if AudioUnitGetProperty(
                instance,
                K_PARAMETER_LIST,
                0,
                0,
                ids.as_mut_ptr().cast(),
                &mut size,
            ) != 0
            {
                return Ok((Vec::new(), state));
            }
            ids.truncate((size as usize / 4).min(ids.len()));
            let mut parameters = Vec::new();
            for id in ids {
                let mut info: AuParameterInfo = std::mem::zeroed();
                let mut info_size = std::mem::size_of::<AuParameterInfo>() as u32;
                let status = AudioUnitGetProperty(
                    instance,
                    K_PARAMETER_INFO,
                    0,
                    id,
                    (&mut info as *mut AuParameterInfo).cast(),
                    &mut info_size,
                );
                if status != 0 {
                    continue;
                }
                let end = info.name.iter().position(|&b| b == 0).unwrap_or(52);
                let mut name = String::from_utf8_lossy(&info.name[..end]).into_owned();
                let has_cf_name = info.flags & K_HAS_CF_NAME != 0 && !info.cf_name.is_null();
                if has_cf_name {
                    let cf_name = cf_to_string(info.cf_name);
                    if !cf_name.is_empty() {
                        name = cf_name;
                    }
                }
                if info.flags & K_CF_NAME_RELEASE != 0 {
                    if has_cf_name {
                        CFRelease(info.cf_name);
                    }
                    if info.unit == K_UNIT_CUSTOM && !info.unit_name.is_null() {
                        CFRelease(info.unit_name);
                    }
                }
                if info.flags & K_IS_WRITABLE == 0 {
                    continue;
                }
                let item_count = au_item_count(&info);
                let mut raw: f32 = 0.0;
                let value = if AudioUnitGetParameter(instance, id, 0, 0, &mut raw) == 0
                    && raw.is_finite()
                {
                    au_value(&info, raw, item_count)
                } else {
                    None
                };
                parameters.push(PluginParameter {
                    id: i64::from(id),
                    name,
                    item_count,
                    value,
                });
            }
            Ok((parameters, state))
        }
    }

    // ---- VST2 --------------------------------------------------------------

    const EFF_OPEN: i32 = 0;
    const EFF_CLOSE: i32 = 1;
    const EFF_GET_PARAM_NAME: i32 = 8;
    const EFF_GET_CHUNK: i32 = 23;
    const EFF_SET_CHUNK: i32 = 24;
    const AUDIO_MASTER_VERSION: i32 = 1;
    const AUDIO_MASTER_CURRENT_ID: i32 = 6;
    const VST_MAGIC: i32 = i32::from_be_bytes(*b"VstP");

    type DispatchFn =
        unsafe extern "C" fn(*mut AEffect, i32, i32, isize, *mut c_void, f32) -> isize;
    type GetParamFn = unsafe extern "C" fn(*mut AEffect, i32) -> f32;
    type SetParamFn = unsafe extern "C" fn(*mut AEffect, i32, f32);

    #[repr(C)]
    struct AEffect {
        magic: i32,
        dispatcher: Option<DispatchFn>,
        process: *const c_void,
        set_parameter: Option<SetParamFn>,
        get_parameter: Option<GetParamFn>,
        num_programs: i32,
        num_params: i32,
    }

    /// The callbacks of an `AEffect`, checked to be non-null.
    #[derive(Clone, Copy)]
    struct Callbacks {
        dispatcher: DispatchFn,
        set_parameter: SetParamFn,
        get_parameter: GetParamFn,
    }

    /// The unique ID `audio_master` reports; it picks the sub-plug-in of a shell plug-in.
    static CURRENT_ID: AtomicI64 = AtomicI64::new(0);

    unsafe extern "C" fn audio_master(
        _effect: *mut AEffect,
        opcode: i32,
        _index: i32,
        _value: isize,
        _ptr: *mut c_void,
        _opt: f32,
    ) -> isize {
        match opcode {
            AUDIO_MASTER_VERSION => 2400,
            AUDIO_MASTER_CURRENT_ID => CURRENT_ID.load(Ordering::Relaxed) as isize,
            _ => 0,
        }
    }

    /// Every parameter of a VST2 plug-in after loading `preset`; Live's VST2 parameter ID is the
    /// index. `export` also returns the state Live stores.
    pub fn scan_vst2(
        module: &str,
        unique_id: i64,
        preset: Option<&Vst2Preset>,
        export: Option<Vst2Export>,
    ) -> Result<(Vec<PluginParameter>, Option<Vec<u8>>), Stop> {
        let name = file_name(module);
        let path_details = || details(&[("path", module.to_string())]);
        CURRENT_ID.store(unique_id, Ordering::Relaxed);
        let _redirect = StdoutToStderr::new();
        let bundle = load_bundle(module)?;
        let mut entry = symbol(bundle, "VSTPluginMain");
        if entry.is_null() {
            entry = symbol(bundle, "main_macho");
        }
        if entry.is_null() {
            return Err(load_failed(
                format!("{name} is not a VST2 plug-in"),
                path_details(),
            ));
        }
        // SAFETY: VST2 entry point and AEffect calls follow the VST 2.4 ABI.
        unsafe {
            let main: unsafe extern "C" fn(DispatchFn) -> *mut AEffect = std::mem::transmute(entry);
            let effect = main(audio_master);
            if effect.is_null() {
                return Err(load_failed(
                    format!("{name}: VSTPluginMain returned nothing"),
                    path_details(),
                ));
            }
            if (*effect).magic != VST_MAGIC {
                return Err(load_failed(
                    format!("{name} returned an invalid AEffect"),
                    path_details(),
                ));
            }
            let (Some(dispatcher), Some(set_parameter), Some(get_parameter)) = (
                (*effect).dispatcher,
                (*effect).set_parameter,
                (*effect).get_parameter,
            ) else {
                return Err(load_failed(
                    format!("{name} returned an incomplete AEffect"),
                    path_details(),
                ));
            };
            let callbacks = Callbacks {
                dispatcher,
                set_parameter,
                get_parameter,
            };
            dispatcher(effect, EFF_OPEN, 0, 0, std::ptr::null_mut(), 0.0);
            // The chunk outlives effClose, as in Python, in case the plug-in reads it lazily.
            let mut chunk = preset.and_then(|p| p.chunk.clone());
            let result = vst2_session(
                effect,
                callbacks,
                name,
                preset,
                chunk.as_deref_mut(),
                export,
                path_details,
            );
            dispatcher(effect, EFF_CLOSE, 0, 0, std::ptr::null_mut(), 0.0);
            result
        }
    }

    unsafe fn vst2_session(
        effect: *mut AEffect,
        callbacks: Callbacks,
        name: &str,
        preset: Option<&Vst2Preset>,
        chunk: Option<&mut [u8]>,
        export: Option<Vst2Export>,
        path_details: impl Fn() -> Map<String, Value>,
    ) -> Result<(Vec<PluginParameter>, Option<Vec<u8>>), Stop> {
        // SAFETY (caller): effect is an open AEffect.
        unsafe {
            let dispatcher = callbacks.dispatcher;
            let num_params = (*effect).num_params.max(0);
            if let Some(preset) = preset {
                if let Some(data) = chunk {
                    let index = if preset.bank { 0 } else { 1 };
                    dispatcher(
                        effect,
                        EFF_SET_CHUNK,
                        index,
                        data.len() as isize,
                        data.as_mut_ptr().cast(),
                        0.0,
                    );
                } else if let Some(values) = &preset.values {
                    for (index, value) in values.iter().take(num_params as usize).enumerate() {
                        (callbacks.set_parameter)(effect, index as i32, *value as f32);
                    }
                }
            }
            let mut parameters = Vec::new();
            for index in 0..num_params {
                let mut buffer = [0u8; 256];
                dispatcher(
                    effect,
                    EFF_GET_PARAM_NAME,
                    index,
                    0,
                    buffer.as_mut_ptr().cast(),
                    0.0,
                );
                let end = buffer.iter().position(|&b| b == 0).unwrap_or(256);
                let value = f64::from((callbacks.get_parameter)(effect, index));
                parameters.push(PluginParameter {
                    id: i64::from(index),
                    name: String::from_utf8_lossy(&buffer[..end]).into_owned(),
                    item_count: None,
                    value: value.is_finite().then_some(value),
                });
            }
            match export {
                None => Ok((parameters, None)),
                Some(chunk @ (Vst2Export::BankChunk | Vst2Export::ProgramChunk)) => {
                    let mut pointer: *mut c_void = std::ptr::null_mut();
                    let size = dispatcher(
                        effect,
                        EFF_GET_CHUNK,
                        i32::from(chunk == Vst2Export::ProgramChunk),
                        0,
                        (&mut pointer as *mut *mut c_void).cast(),
                        0.0,
                    );
                    if size <= 0 || pointer.is_null() {
                        return Err(load_failed(
                            format!("{name} returned no state chunk"),
                            path_details(),
                        ));
                    }
                    let state =
                        std::slice::from_raw_parts(pointer as *const u8, size as usize).to_vec();
                    Ok((parameters, Some(state)))
                }
                Some(Vst2Export::Params) => {
                    let program = preset.map_or("", |p| p.name.as_str());
                    let mut state: Vec<u8> = program
                        .chars()
                        .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
                        .take(27)
                        .collect();
                    state.resize(28, 0);
                    for parameter in &parameters {
                        state.extend((parameter.value.unwrap_or(0.0) as f32).to_le_bytes());
                    }
                    Ok((parameters, Some(state)))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fxp_header(magic: &[u8], unique_id: i32, count: i32, name: &[u8]) -> Vec<u8> {
        let mut data = b"CcnK".to_vec();
        data.extend(0i32.to_be_bytes());
        data.extend(magic);
        data.extend(1i32.to_be_bytes());
        data.extend(unique_id.to_be_bytes());
        data.extend(1i32.to_be_bytes());
        data.extend(count.to_be_bytes());
        let mut padded = name.to_vec();
        padded.resize(28, 0);
        data.extend(padded);
        data
    }

    #[test]
    fn parse_fxp_reads_values_and_chunks() {
        let mut values = fxp_header(b"FxCk", 1_234, 2, b"Init");
        values.extend(0.5f32.to_be_bytes());
        values.extend(0.25f32.to_be_bytes());
        let parsed = parse_fxp(&values).ok().unwrap();
        assert_eq!(parsed.unique_id, 1_234);
        assert_eq!(parsed.name, "Init");
        assert_eq!(parsed.values, Some(vec![0.5, 0.25]));

        let mut chunk = fxp_header(b"FPCh", 7, 0, b"Lead");
        chunk.extend(3i32.to_be_bytes());
        chunk.extend(b"abc");
        let parsed = parse_fxp(&chunk).ok().unwrap();
        assert_eq!(parsed.chunk.as_deref(), Some(&b"abc"[..]));
        assert!(!parsed.bank);

        let mut bad = fxp_header(b"Nope", 7, 0, b"");
        bad.extend([0u8; 8]);
        match parse_fxp(&bad) {
            Err(Stop::Error(e)) => {
                assert_eq!(
                    e.message,
                    "Invalid plug-in preset: unsupported VST2 preset type b'Nope'"
                )
            }
            _ => panic!("expected INVALID_ARGUMENT"),
        }
        let mut short = fxp_header(b"FxCk", 7, 9, b"");
        short.extend([0u8; 8]);
        assert!(parse_fxp(&short).is_err());
    }

    #[test]
    fn parse_vstpreset_reads_class_and_chunks() {
        assert_eq!(hex_decode(" 0a\n0B "), Some(vec![0x0a, 0x0b]));
        assert_eq!(hex_decode("0 a"), None);
        assert_eq!(hex_decode("+1"), None);
        assert_eq!(bytes_repr(b"a'b"), "b\"a'b\"");
        assert_eq!(bytes_repr(b"a'\""), "b'a\\'\"'");
        let class_id = "5653545866737266736572756d000000";
        let mut data = b"VST3".to_vec();
        data.extend(1i32.to_le_bytes());
        data.extend(class_id.as_bytes());
        let comp_offset = 48i64;
        data.extend(0i64.to_le_bytes());
        data.extend(b"COMP");
        let cont_offset = data.len() as i64;
        data.extend(b"ct");
        let list_offset = data.len() as i64;
        data[40..48].copy_from_slice(&list_offset.to_le_bytes());
        data.extend(b"List");
        data.extend(2i32.to_le_bytes());
        for (id, offset, size) in [(b"Comp", comp_offset, 4i64), (b"Cont", cont_offset, 2)] {
            data.extend(id);
            data.extend(offset.to_le_bytes());
            data.extend(size.to_le_bytes());
        }
        let parsed = parse_vstpreset(&data).ok().unwrap();
        assert_eq!(parsed.class_id, hex_decode(class_id).unwrap());
        assert_eq!(parsed.component, b"COMP");
        assert_eq!(parsed.controller.as_deref(), Some(&b"ct"[..]));
        assert!(parse_vstpreset(b"nope").is_err());
    }

    fn invalid_message<T: std::fmt::Debug>(result: Result<T, Stop>) -> String {
        match result {
            Err(Stop::Error(e)) => {
                assert_eq!(e.code, "INVALID_ARGUMENT");
                e.message
                    .trim_start_matches("Invalid plug-in preset: ")
                    .to_string()
            }
            Err(Stop::Fallback) => panic!("unexpected fallback"),
            Ok(value) => panic!("expected INVALID_ARGUMENT, got {value:?}"),
        }
    }

    #[test]
    fn parse_fxp_reads_banks_and_rejects_nested_or_short_ones() {
        let mut bank = fxp_header(b"FBCh", 9, 1, b"");
        bank.resize(156, 0);
        bank.extend(2i32.to_be_bytes());
        bank.extend(b"ab");
        let parsed = parse_fxp(&bank).ok().unwrap();
        assert_eq!((parsed.unique_id, parsed.bank), (9, true));
        assert_eq!(parsed.chunk.as_deref(), Some(&b"ab"[..]));

        let mut short = fxp_header(b"FBCh", 9, 1, b"");
        short.resize(100, 0);
        assert_eq!(
            invalid_message(parse_fxp(&short)),
            "the preset chunk is shorter than its size"
        );

        let mut program = fxp_header(b"FPCh", 9, 0, b"Pad");
        program.extend(1i32.to_be_bytes());
        program.push(b'z');
        let mut wrapped = fxp_header(b"FxBk", 9, 1, b"");
        wrapped.resize(156, 0);
        wrapped.extend(&program);
        let parsed = parse_fxp(&wrapped).ok().unwrap();
        assert_eq!(parsed.name, "Pad");
        assert_eq!(parsed.chunk.as_deref(), Some(&b"z"[..]));
        assert!(!parsed.bank && parsed.values.is_none());

        let mut values = fxp_header(b"FxCk", 9, 1, b"Init");
        values.extend(0.5f32.to_be_bytes());
        let mut bank_of_values = fxp_header(b"FxBk", 9, 1, b"");
        bank_of_values.resize(156, 0);
        bank_of_values.extend(&values);
        assert_eq!(
            parse_fxp(&bank_of_values).ok().unwrap().values,
            Some(vec![0.5])
        );

        let mut nested = fxp_header(b"FxBk", 9, 1, b"");
        nested.resize(156, 0);
        nested.extend(&wrapped);
        assert_eq!(
            invalid_message(parse_fxp(&nested)),
            "unsupported VST2 preset type b'FxBk'"
        );
    }

    #[test]
    fn parse_vstpreset_rejects_truncated_and_out_of_bounds_lists() {
        let class_id = "5653545866737266736572756d000000";
        let good = vstpreset_bytes(class_id, b"COMP", None);
        let parsed = parse_vstpreset(&good).ok().unwrap();
        assert_eq!(parsed.component, b"COMP");
        assert_eq!(parsed.controller, None);

        let list = good.len() - 8 - 20 * 2;
        let with_offset = |offset: i64| {
            let mut data = good.clone();
            data[40..48].copy_from_slice(&offset.to_le_bytes());
            data
        };
        for offset in [-1, 0, 47, good.len() as i64 - 4, i64::MAX] {
            assert_eq!(
                invalid_message(parse_vstpreset(&with_offset(offset))),
                "missing chunk list"
            );
        }
        let mut truncated = good.clone();
        truncated.truncate(good.len() - 1);
        assert_eq!(
            invalid_message(parse_vstpreset(&truncated)),
            "the chunk list is truncated"
        );
        for count in [-1i32, i32::MAX] {
            let mut data = good.clone();
            data[list + 4..list + 8].copy_from_slice(&count.to_le_bytes());
            assert_eq!(
                invalid_message(parse_vstpreset(&data)),
                "the chunk list is truncated"
            );
        }
        for (offset, size) in [(-1i64, 4i64), (48, -1), (48, 1 << 40), (i64::MAX, 1)] {
            let mut data = good.clone();
            data[list + 12..list + 20].copy_from_slice(&offset.to_le_bytes());
            data[list + 20..list + 28].copy_from_slice(&size.to_le_bytes());
            assert_eq!(
                invalid_message(parse_vstpreset(&data)),
                "a chunk lies outside the file"
            );
        }
    }

    #[test]
    fn hex_decode_accepts_only_hex_digit_pairs() {
        assert_eq!(hex_decode("0aFf"), Some(vec![0x0a, 0xff]));
        assert_eq!(hex_decode(""), Some(Vec::new()));
        for bad in ["+a", "-1", "abc", "zz", "é0"] {
            assert_eq!(hex_decode(bad), None, "{bad}");
        }
    }
}
