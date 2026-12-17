"""List an installed plug-in's parameters by loading its binary (macOS).

Live's Configure stores a plug-in parameter in the set by the plug-in's own
parameter ID, which only the plug-in knows. VST3 IDs come from
``IEditController``, AU IDs from ``kAudioUnitProperty_ParameterList`` and VST2
IDs are parameter indices. The plug-in runs inside this process, so stdout is
pointed at stderr while it is loaded to keep plug-in logging out of the JSON.

Live reads a configured VST3 parameter's value from the plug-in, but for VST2
and AU it trusts the value stored in the set. The VST2 and AU scans therefore
restore the state saved in the set first and report each parameter's value.
"""

from __future__ import annotations

import ctypes as C
import math
import os
import struct
import sys
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Literal

from ..errors import AppError, ErrorCode, ExitCode

#: What a VST2 preset load exports: Live's ``FBCh`` bank chunk, ``FPCh`` program chunk or
#: a 28-byte program name followed by little-endian parameter values.
Vst2Export = Literal["bank_chunk", "program_chunk", "params"]


@dataclass(frozen=True, slots=True)
class PluginParameter:
    id: int
    name: str
    #: Number of choices for an AU indexed or boolean parameter, which Live keeps in an enum slot.
    item_count: int | None = None
    #: Current value as Live stores it (0-1, or the choice index for enum slots); None for VST3.
    value: float | None = None

    def to_dict(self) -> dict[str, Any]:
        return {
            "id": self.id,
            "name": self.name,
            "item_count": self.item_count,
            "value": self.value,
        }


def load_failed(message: str, **details: Any) -> AppError:
    return AppError(
        error_code=ErrorCode.PLUGIN_LOAD_FAILED,
        message=message,
        hint="Check that the plug-in is installed and opens in Live, then retry.",
        exit_code=ExitCode.EXECUTION_FAILED,
        details=details or None,
    )


@contextmanager
def _stdout_to_stderr() -> Iterator[None]:
    sys.stdout.flush()
    saved = os.dup(1)
    os.dup2(2, 1)
    try:
        yield
    finally:
        C.CDLL(None).fflush(None)  # flush C stdio the plug-in filled while fd 1 is stderr
        os.dup2(saved, 1)
        os.close(saved)


def require_macos() -> None:
    if sys.platform != "darwin":
        raise AppError(
            error_code=ErrorCode.UNSUPPORTED_OS,
            message="Listing plug-in parameters needs macOS",
            hint="Run this command on the Mac where Live and the plug-in are installed.",
            exit_code=ExitCode.EXECUTION_FAILED,
        )


_UTF8 = 0x08000100


def _cf() -> C.CDLL:
    cf = C.CDLL("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
    cf.CFURLCreateFromFileSystemRepresentation.restype = C.c_void_p
    cf.CFURLCreateFromFileSystemRepresentation.argtypes = [
        C.c_void_p,
        C.c_char_p,
        C.c_long,
        C.c_bool,
    ]
    cf.CFBundleCreate.restype = C.c_void_p
    cf.CFBundleCreate.argtypes = [C.c_void_p, C.c_void_p]
    cf.CFBundleLoadExecutable.restype = C.c_bool
    cf.CFBundleLoadExecutable.argtypes = [C.c_void_p]
    cf.CFBundleGetFunctionPointerForName.restype = C.c_void_p
    cf.CFBundleGetFunctionPointerForName.argtypes = [C.c_void_p, C.c_void_p]
    cf.CFStringCreateWithCString.restype = C.c_void_p
    cf.CFStringCreateWithCString.argtypes = [C.c_void_p, C.c_char_p, C.c_uint32]
    cf.CFStringGetCString.restype = C.c_bool
    cf.CFStringGetCString.argtypes = [C.c_void_p, C.c_char_p, C.c_long, C.c_uint32]
    cf.CFRelease.argtypes = [C.c_void_p]
    cf.CFDataCreate.restype = C.c_void_p
    cf.CFDataCreate.argtypes = [C.c_void_p, C.c_char_p, C.c_long]
    cf.CFPropertyListCreateWithData.restype = C.c_void_p
    cf.CFPropertyListCreateWithData.argtypes = [
        C.c_void_p,
        C.c_void_p,
        C.c_ulong,
        C.c_void_p,
        C.c_void_p,
    ]
    cf.CFPropertyListCreateData.restype = C.c_void_p
    cf.CFPropertyListCreateData.argtypes = [
        C.c_void_p,
        C.c_void_p,
        C.c_ulong,
        C.c_ulong,
        C.c_void_p,
    ]
    cf.CFDataGetLength.restype = C.c_long
    cf.CFDataGetLength.argtypes = [C.c_void_p]
    cf.CFDataGetBytePtr.restype = C.c_void_p
    cf.CFDataGetBytePtr.argtypes = [C.c_void_p]
    return cf


def _cf_to_str(cf: C.CDLL, ref: int | None) -> str:
    if not ref:
        return ""
    buffer = C.create_string_buffer(1024)
    return buffer.value.decode() if cf.CFStringGetCString(ref, buffer, 1024, _UTF8) else ""


def _load_bundle(cf: C.CDLL, path: Path) -> int:
    raw = str(path).encode()
    url = cf.CFURLCreateFromFileSystemRepresentation(None, raw, len(raw), True)
    bundle = cf.CFBundleCreate(None, url) if url else None
    if url:
        cf.CFRelease(url)
    if bundle and not cf.CFBundleLoadExecutable(bundle):
        cf.CFRelease(bundle)
        bundle = None
    if not bundle:
        raise load_failed(f"Could not load plug-in bundle {path}", path=str(path))
    return bundle


def _symbol(cf: C.CDLL, bundle: int, name: str) -> int | None:
    ref = cf.CFStringCreateWithCString(None, name.encode(), _UTF8)
    try:
        return cf.CFBundleGetFunctionPointerForName(bundle, ref)
    finally:
        if ref:
            cf.CFRelease(ref)


# ---- VST3 ----------------------------------------------------------------

_TRESULT = C.c_int32
_K_CAN_AUTOMATE = 1
_K_IS_READ_ONLY = 1 << 1
_K_IS_HIDDEN = 1 << 4
_K_IS_PROGRAM_CHANGE = 1 << 15
_K_IS_BYPASS = 1 << 16  # Live shows the bypass parameter as Device On
_K_SKIP = _K_IS_READ_ONLY | _K_IS_HIDDEN | _K_IS_PROGRAM_CHANGE | _K_IS_BYPASS


def _iid(*words: int) -> bytes:
    return b"".join(word.to_bytes(4, "big") for word in words)


_FUNKNOWN = _iid(0, 0, 0xC0000000, 0x46)
_ICOMPONENT = _iid(0xE831FF31, 0xF2D54301, 0x928EBBEE, 0x25697802)
_IEDITCONTROLLER = _iid(0xDCD7BBE3, 0x7742448D, 0xA874AACC, 0x979C759E)
_IHOSTAPPLICATION = _iid(0x58E595CC, 0xDB2D4969, 0x8B6AAF8C, 0x36A664E5)
_ICONNECTIONPOINT = _iid(0x70A4156F, 0x6E6E4026, 0x989148BF, 0xAA60D8D1)


class _ParameterInfo(C.Structure):
    _fields_ = [
        ("id", C.c_uint32),
        ("title", C.c_uint16 * 128),
        ("short_title", C.c_uint16 * 128),
        ("units", C.c_uint16 * 128),
        ("step_count", C.c_int32),
        ("default_normalized", C.c_double),
        ("unit_id", C.c_int32),
        ("flags", C.c_int32),
    ]


def _utf16(units: Any) -> str:
    chars = list(units)
    end = chars.index(0) if 0 in chars else len(chars)
    return b"".join(char.to_bytes(2, "little") for char in chars[:end]).decode(
        "utf-16-le", "replace"
    )


def _method(obj: int, index: int, restype: Any, *argtypes: Any) -> Callable[..., Any]:
    vtable = C.cast(C.cast(obj, C.POINTER(C.c_void_p))[0], C.POINTER(C.c_void_p))
    return C.CFUNCTYPE(restype, C.c_void_p, *argtypes)(vtable[index])


class _Host:
    """A minimal ``IHostApplication``; some plug-ins refuse a null host context."""

    _QI = C.CFUNCTYPE(_TRESULT, C.c_void_p, C.c_void_p, C.POINTER(C.c_void_p))
    _REF = C.CFUNCTYPE(C.c_uint32, C.c_void_p)
    _NAME = C.CFUNCTYPE(_TRESULT, C.c_void_p, C.POINTER(C.c_uint16))
    _CREATE = C.CFUNCTYPE(_TRESULT, C.c_void_p, C.c_void_p, C.c_void_p, C.POINTER(C.c_void_p))

    def __init__(self) -> None:
        def qi(this: int, iid: int, out: Any) -> int:
            if C.string_at(iid, 16) in (_FUNKNOWN, _IHOSTAPPLICATION):
                out[0] = this
                return 0
            out[0] = None
            return 1

        def name(_this: int, out: Any) -> int:
            for index, char in enumerate("ableton-cli\0"):
                out[index] = ord(char)
            return 0

        def create(_this: int, _cid: int, _iid: int, out: Any) -> int:
            # shortcut: no IMessage/IAttributeList, so connected plug-ins cannot send messages;
            # implement them if a plug-in crashes on a null allocateMessage().
            out[0] = None
            return 1

        self._callbacks = (
            self._QI(qi),
            self._REF(lambda _this: 1),
            self._REF(lambda _this: 1),
            self._NAME(name),
            self._CREATE(create),
        )
        self._vtable = (C.c_void_p * 5)(*(C.cast(cb, C.c_void_p) for cb in self._callbacks))
        self._object = C.c_void_p(C.addressof(self._vtable))

    @property
    def pointer(self) -> int:
        return C.addressof(self._object)


def _vst3_parameters(controller: int) -> list[PluginParameter]:
    count = _method(controller, 8, C.c_int32)(controller)
    get_info = _method(controller, 9, _TRESULT, C.c_int32, C.POINTER(_ParameterInfo))
    parameters: list[PluginParameter] = []
    for index in range(count):
        info = _ParameterInfo()
        if get_info(controller, index, C.byref(info)) != 0:
            continue
        if not info.flags & _K_CAN_AUTOMATE or info.flags & _K_SKIP:
            continue
        parameters.append(PluginParameter(id=info.id, name=_utf16(info.title)))
    return parameters


def scan_vst3(module: Path, class_id: bytes) -> list[PluginParameter]:
    """Automatable parameters of the VST3 class ``class_id`` in ``module``."""
    require_macos()
    cf = _cf()
    with _stdout_to_stderr():
        bundle = _load_bundle(cf, module)
        entry = _symbol(cf, bundle, "bundleEntry")
        if entry and not C.CFUNCTYPE(C.c_bool, C.c_void_p)(entry)(bundle):
            raise load_failed(f"{module.name}: bundleEntry failed", path=str(module))
        get_factory = _symbol(cf, bundle, "GetPluginFactory")
        if not get_factory:
            raise load_failed(f"{module.name} is not a VST3 module", path=str(module))
        factory = C.CFUNCTYPE(C.c_void_p)(get_factory)()
        if not factory:
            raise load_failed(f"{module.name}: GetPluginFactory returned nothing", path=str(module))
        try:
            return _vst3_factory_parameters(module, factory, class_id)
        finally:
            _method(factory, 2, C.c_uint32)(factory)


def _vst3_factory_parameters(module: Path, factory: int, class_id: bytes) -> list[PluginParameter]:
    host = _Host()
    create = _method(factory, 6, _TRESULT, C.c_char_p, C.c_char_p, C.POINTER(C.c_void_p))
    component = C.c_void_p()
    if create(factory, class_id, _ICOMPONENT, C.byref(component)) != 0 or not component:
        raise load_failed(
            f"{module.name} has no VST3 class {class_id.hex()}",
            path=str(module),
            class_id=class_id.hex(),
        )
    comp = component.value
    try:
        _method(comp, 3, _TRESULT, C.c_void_p)(comp, host.pointer)
        controller_cid = (C.c_uint8 * 16)()
        controller = C.c_void_p()
        separate = bool(
            _method(comp, 5, _TRESULT, C.c_void_p)(comp, controller_cid) == 0
            and any(controller_cid)
            and create(factory, bytes(controller_cid), _IEDITCONTROLLER, C.byref(controller)) == 0
            and controller.value
        )
        points: list[int] = []
        if separate:
            _method(controller.value, 3, _TRESULT, C.c_void_p)(controller.value, host.pointer)
            points = _connect(comp, controller.value)
        else:
            controller = C.c_void_p()
            query = _method(comp, 0, _TRESULT, C.c_char_p, C.POINTER(C.c_void_p))
            if query(comp, _IEDITCONTROLLER, C.byref(controller)) != 0 or not controller.value:
                raise load_failed(f"{module.name} has no edit controller", path=str(module))
        try:
            return _vst3_parameters(controller.value)
        finally:
            _disconnect(points)
            if separate:
                _method(controller.value, 4, _TRESULT)(controller.value)
            _method(controller.value, 2, C.c_uint32)(controller.value)
    finally:
        _method(comp, 4, _TRESULT)(comp)
        _method(comp, 2, C.c_uint32)(comp)


def _connect(comp: int, controller: int) -> list[int]:
    """Connect a component and its separate controller as hosts do; some list parameters then."""
    points: list[int] = []
    for obj in (comp, controller):
        point = C.c_void_p()
        query = _method(obj, 0, _TRESULT, C.c_char_p, C.POINTER(C.c_void_p))
        if query(obj, _ICONNECTIONPOINT, C.byref(point)) == 0 and point.value:
            points.append(point.value)
    if len(points) != 2:
        _disconnect(points, connected=False)
        return []
    for point, other in zip(points, reversed(points), strict=True):
        _method(point, 3, _TRESULT, C.c_void_p)(point, other)
    return points


def _disconnect(points: list[int], *, connected: bool = True) -> None:
    for point, other in zip(points, reversed(points), strict=True):
        if connected:
            _method(point, 4, _TRESULT, C.c_void_p)(point, other)
        _method(point, 2, C.c_uint32)(point)


# ---- Audio Unit ----------------------------------------------------------

_K_PARAMETER_LIST = 3
_K_PARAMETER_INFO = 4
_K_CLASS_INFO = 0
_XML_PLIST_FORMAT = 100
_K_HAS_CF_NAME = 1 << 27
_K_CF_NAME_RELEASE = 1 << 4
_K_IS_WRITABLE = 1 << 31
_K_UNIT_INDEXED = 1
_K_UNIT_BOOLEAN = 2
_K_UNIT_CUSTOM = 26
_I64_MAX = 2**63 - 1


class _ComponentDescription(C.Structure):
    _fields_ = [
        ("type", C.c_uint32),
        ("subtype", C.c_uint32),
        ("manufacturer", C.c_uint32),
        ("flags", C.c_uint32),
        ("flags_mask", C.c_uint32),
    ]


class _AUParameterInfo(C.Structure):
    _fields_ = [
        ("name", C.c_char * 52),
        ("unit_name", C.c_void_p),
        ("clump_id", C.c_uint32),
        ("cf_name", C.c_void_p),
        ("unit", C.c_uint32),
        ("min_value", C.c_float),
        ("max_value", C.c_float),
        ("default_value", C.c_float),
        ("flags", C.c_uint32),
    ]


def _audio_toolbox() -> C.CDLL:
    au = C.CDLL("/System/Library/Frameworks/AudioToolbox.framework/AudioToolbox")
    au.AudioComponentFindNext.restype = C.c_void_p
    au.AudioComponentFindNext.argtypes = [C.c_void_p, C.POINTER(_ComponentDescription)]
    au.AudioComponentInstanceNew.argtypes = [C.c_void_p, C.POINTER(C.c_void_p)]
    au.AudioComponentInstanceDispose.argtypes = [C.c_void_p]
    au.AudioUnitGetPropertyInfo.argtypes = [
        C.c_void_p,
        C.c_uint32,
        C.c_uint32,
        C.c_uint32,
        C.POINTER(C.c_uint32),
        C.c_void_p,
    ]
    au.AudioUnitGetProperty.argtypes = [
        C.c_void_p,
        C.c_uint32,
        C.c_uint32,
        C.c_uint32,
        C.c_void_p,
        C.POINTER(C.c_uint32),
    ]
    au.AudioUnitSetProperty.argtypes = [
        C.c_void_p,
        C.c_uint32,
        C.c_uint32,
        C.c_uint32,
        C.c_void_p,
        C.c_uint32,
    ]
    au.AudioUnitGetParameter.argtypes = [
        C.c_void_p,
        C.c_uint32,
        C.c_uint32,
        C.c_uint32,
        C.POINTER(C.c_float),
    ]
    return au


def _saturating_int(value: float) -> int:
    """Rust's saturating ``value as i64``: NaN is 0, infinities clamp to the i64 range."""
    if math.isnan(value):
        return 0
    if math.isinf(value):
        return _I64_MAX if value > 0 else -_I64_MAX - 1
    return max(-_I64_MAX - 1, min(_I64_MAX, int(value)))


def _au_item_count(info: _AUParameterInfo) -> int | None:
    if info.unit == _K_UNIT_BOOLEAN:
        return 2
    if info.unit == _K_UNIT_INDEXED:
        count = _saturating_int(info.max_value) - _saturating_int(info.min_value) + 1
        return max(1, min(_I64_MAX, count))
    return None


def _au_value(info: _AUParameterInfo, raw: float, item_count: int | None) -> float | None:
    if item_count is not None:
        offset = raw - info.min_value
        return float(round(offset)) if math.isfinite(offset) else None
    span = info.max_value - info.min_value
    value = (raw - info.min_value) / span if span else 0.0
    return value if math.isfinite(value) else None


def _restore_au_state(cf: C.CDLL, au: C.CDLL, instance: C.c_void_p, class_info: bytes) -> None:
    data = cf.CFDataCreate(None, class_info, len(class_info))
    plist = cf.CFPropertyListCreateWithData(None, data, 0, None, None) if data else None
    try:
        if not plist:
            raise load_failed("The Audio Unit state saved in the set is not a property list")
        holder = C.c_void_p(plist)
        status = au.AudioUnitSetProperty(
            instance, _K_CLASS_INFO, 0, 0, C.byref(holder), C.sizeof(holder)
        )
        if status != 0:
            raise load_failed(f"The Audio Unit rejected the state saved in the set ({status})")
    finally:
        for ref in (plist, data):
            if ref:
                cf.CFRelease(ref)


def _au_class_info_xml(cf: C.CDLL, au: C.CDLL, instance: C.c_void_p) -> bytes:
    holder = C.c_void_p()
    size = C.c_uint32(C.sizeof(holder))
    if au.AudioUnitGetProperty(instance, _K_CLASS_INFO, 0, 0, C.byref(holder), C.byref(size)):
        raise load_failed("The Audio Unit did not return its state")
    if not holder.value:
        raise load_failed("The Audio Unit did not return its state")
    data = cf.CFPropertyListCreateData(None, holder, _XML_PLIST_FORMAT, 0, None)
    cf.CFRelease(holder)
    if not data:
        raise load_failed("The Audio Unit state could not be written as a property list")
    try:
        length, pointer = cf.CFDataGetLength(data), cf.CFDataGetBytePtr(data)
        return C.string_at(pointer, length) if length > 0 and pointer else b""
    finally:
        cf.CFRelease(data)


def scan_au(
    component_type: int, subtype: int, manufacturer: int, class_info: bytes | None = None
) -> list[PluginParameter]:
    """Writable global-scope parameters of the Audio Unit with this description.

    With ``class_info`` (the AU state saved in the set) the values are read after restoring it.
    """
    return _au_session(component_type, subtype, manufacturer, class_info, export=False)[0]


def au_preset_state(
    component_type: int, subtype: int, manufacturer: int, preset: bytes
) -> tuple[bytes, list[PluginParameter]]:
    """Load an ``.aupreset`` into the Audio Unit; return the state Live stores and the values."""
    parameters, state = _au_session(component_type, subtype, manufacturer, preset, export=True)
    assert state is not None
    return state, parameters


def _au_session(
    component_type: int,
    subtype: int,
    manufacturer: int,
    class_info: bytes | None,
    *,
    export: bool,
) -> tuple[list[PluginParameter], bytes | None]:
    require_macos()
    cf = _cf()
    au = _audio_toolbox()
    description = _ComponentDescription(component_type, subtype, manufacturer, 0, 0)
    label = "/".join(
        code.to_bytes(4, "big").decode("latin-1")
        for code in (component_type, subtype, manufacturer)
    )
    with _stdout_to_stderr():
        component = au.AudioComponentFindNext(None, C.byref(description))
        if not component:
            raise load_failed(f"Audio Unit {label} is not installed", component=label)
        instance = C.c_void_p()
        if au.AudioComponentInstanceNew(component, C.byref(instance)) != 0 or not instance:
            raise load_failed(f"Could not open Audio Unit {label}", component=label)
        try:
            if class_info is not None:
                _restore_au_state(cf, au, instance, class_info)
            state = _au_class_info_xml(cf, au, instance) if export else None
            size = C.c_uint32(0)
            status = au.AudioUnitGetPropertyInfo(
                instance, _K_PARAMETER_LIST, 0, 0, C.byref(size), None
            )
            if status != 0 or size.value == 0:
                return [], state
            ids = (C.c_uint32 * (size.value // 4))()
            size.value = C.sizeof(ids)
            if au.AudioUnitGetProperty(instance, _K_PARAMETER_LIST, 0, 0, ids, C.byref(size)):
                return [], state
            parameters: list[PluginParameter] = []
            for parameter_id in ids[: size.value // 4]:
                info = _AUParameterInfo()
                info_size = C.c_uint32(C.sizeof(info))
                status = au.AudioUnitGetProperty(
                    instance, _K_PARAMETER_INFO, 0, parameter_id, C.byref(info), C.byref(info_size)
                )
                if status != 0:
                    continue
                name = info.name.decode("utf-8", "replace")
                if info.flags & _K_HAS_CF_NAME and info.cf_name:
                    name = _cf_to_str(cf, info.cf_name) or name
                if info.flags & _K_CF_NAME_RELEASE:
                    if info.flags & _K_HAS_CF_NAME and info.cf_name:
                        cf.CFRelease(info.cf_name)
                    if info.unit == _K_UNIT_CUSTOM and info.unit_name:
                        cf.CFRelease(info.unit_name)
                if not info.flags & _K_IS_WRITABLE:
                    continue
                item_count = _au_item_count(info)
                raw = C.c_float(0.0)
                value = None
                status = au.AudioUnitGetParameter(instance, parameter_id, 0, 0, C.byref(raw))
                if status == 0 and math.isfinite(raw.value):
                    value = _au_value(info, raw.value, item_count)
                parameters.append(
                    PluginParameter(
                        id=int(parameter_id), name=name, item_count=item_count, value=value
                    )
                )
            return parameters, state
        finally:
            au.AudioComponentInstanceDispose(instance)


# ---- VST2 ----------------------------------------------------------------

_AUDIO_MASTER = C.CFUNCTYPE(
    C.c_ssize_t, C.c_void_p, C.c_int32, C.c_int32, C.c_ssize_t, C.c_void_p, C.c_float
)
_EFF_OPEN, _EFF_CLOSE, _EFF_GET_PARAM_NAME = 0, 1, 8
_EFF_GET_CHUNK, _EFF_SET_CHUNK = 23, 24
_AUDIO_MASTER_VERSION, _AUDIO_MASTER_CURRENT_ID = 1, 6
_VST_MAGIC = int.from_bytes(b"VstP", "big")


class _AEffect(C.Structure):
    _fields_ = [
        ("magic", C.c_int32),
        ("dispatcher", C.c_void_p),
        ("process", C.c_void_p),
        ("set_parameter", C.c_void_p),
        ("get_parameter", C.c_void_p),
        ("num_programs", C.c_int32),
        ("num_params", C.c_int32),
    ]


@dataclass(frozen=True, slots=True)
class Vst2Preset:
    """The parts of an ``.fxp``/``.fxb`` file a VST2 plug-in loads."""

    unique_id: int
    name: str
    chunk: bytes | None = None
    bank: bool = False
    values: tuple[float, ...] | None = None


def parse_fxp(data: bytes) -> Vst2Preset:
    """Parse a VST2 program (``.fxp``) or bank (``.fxb``) file; all fields are big-endian."""
    return _parse_fxp(data, allow_bank=True)


def _parse_fxp(data: bytes, *, allow_bank: bool) -> Vst2Preset:
    if len(data) < 60 or data[:4] != b"CcnK":
        raise _preset_invalid("not a VST2 preset (missing CcnK header)")
    magic = data[8:12]
    unique_id, count = struct.unpack(">i", data[16:20])[0], struct.unpack(">i", data[24:28])[0]
    if magic in (b"FxCk", b"FPCh"):
        name = data[28:56].split(b"\0", 1)[0].decode("latin-1")
        if magic == b"FxCk":
            return Vst2Preset(unique_id, name, values=_floats(data, 56, count))
        return Vst2Preset(unique_id, name, chunk=_sized(data, 56))
    if magic == b"FBCh" and allow_bank:
        return Vst2Preset(unique_id, "", chunk=_sized(data, 156), bank=True)
    if magic == b"FxBk" and allow_bank:
        # A bank of programs: load its first program, which is a program chunk or values.
        program = _parse_fxp(data[156:], allow_bank=False)
        return Vst2Preset(unique_id, program.name, chunk=program.chunk, values=program.values)
    raise _preset_invalid(f"unsupported VST2 preset type {magic!r}")


def _floats(data: bytes, offset: int, count: int) -> tuple[float, ...]:
    if count < 0 or len(data) < offset + 4 * count:
        raise _preset_invalid("the preset is shorter than its parameter count")
    return struct.unpack(f">{count}f", data[offset : offset + 4 * count])


def _sized(data: bytes, offset: int) -> bytes:
    if len(data) < offset + 4:
        raise _preset_invalid("the preset chunk is shorter than its size")
    size = struct.unpack(">i", data[offset : offset + 4])[0]
    if size < 0 or len(data) < offset + 4 + size:
        raise _preset_invalid("the preset chunk is shorter than its size")
    return data[offset + 4 : offset + 4 + size]


def _preset_invalid(problem: str) -> AppError:
    return AppError(
        error_code=ErrorCode.INVALID_ARGUMENT,
        message=f"Invalid plug-in preset: {problem}",
        hint="Pass a preset file saved by this plug-in.",
        exit_code=ExitCode.INVALID_ARGUMENT,
    )


def scan_vst2(
    module: Path, unique_id: int, chunk: bytes | None = None, *, bank: bool = True
) -> list[PluginParameter]:
    """Every parameter of a VST2 plug-in; Live's VST2 parameter ID is the index.

    With ``chunk`` (the plug-in chunk saved in the set) the values are read after loading it.
    """
    state = Vst2Preset(unique_id, "", chunk=chunk, bank=bank) if chunk is not None else None
    return _vst2_session(module, unique_id, state, export=None)[0]


def vst2_preset_state(
    module: Path, unique_id: int, preset: Vst2Preset, *, export: Vst2Export
) -> tuple[bytes, list[PluginParameter]]:
    """Load a preset into a VST2 plug-in; return the state Live stores and the values.

    Live keeps a bank (``FBCh``) or program (``FPCh``) chunk for plug-ins that use chunks,
    otherwise a 28-byte program name followed by little-endian parameter values.
    """
    parameters, state = _vst2_session(module, unique_id, preset, export=export)
    assert state is not None
    return state, parameters


def _vst2_session(
    module: Path, unique_id: int, preset: Vst2Preset | None, *, export: Vst2Export | None
) -> tuple[list[PluginParameter], bytes | None]:
    require_macos()
    cf = _cf()

    def audio_master(
        _effect: int, opcode: int, _index: int, _value: int, _ptr: int, _opt: float
    ) -> int:
        if opcode == _AUDIO_MASTER_VERSION:
            return 2400
        if opcode == _AUDIO_MASTER_CURRENT_ID:
            return unique_id  # picks the sub-plug-in of a shell plug-in
        return 0

    callback = _AUDIO_MASTER(audio_master)
    dispatch_type = C.CFUNCTYPE(
        C.c_ssize_t, C.c_void_p, C.c_int32, C.c_int32, C.c_ssize_t, C.c_void_p, C.c_float
    )
    with _stdout_to_stderr():
        bundle = _load_bundle(cf, module)
        entry = _symbol(cf, bundle, "VSTPluginMain") or _symbol(cf, bundle, "main_macho")
        if not entry:
            raise load_failed(f"{module.name} is not a VST2 plug-in", path=str(module))
        effect_ptr = C.CFUNCTYPE(C.c_void_p, _AUDIO_MASTER)(entry)(callback)
        if not effect_ptr:
            raise load_failed(f"{module.name}: VSTPluginMain returned nothing", path=str(module))
        effect = _AEffect.from_address(effect_ptr)
        if effect.magic != _VST_MAGIC:
            raise load_failed(f"{module.name} returned an invalid AEffect", path=str(module))
        if not (effect.dispatcher and effect.get_parameter and effect.set_parameter):
            raise load_failed(f"{module.name} returned an incomplete AEffect", path=str(module))
        dispatcher = dispatch_type(effect.dispatcher)
        get_parameter = C.CFUNCTYPE(C.c_float, C.c_void_p, C.c_int32)(effect.get_parameter)
        set_parameter = C.CFUNCTYPE(None, C.c_void_p, C.c_int32, C.c_float)(effect.set_parameter)
        dispatcher(effect_ptr, _EFF_OPEN, 0, 0, None, 0.0)
        try:
            if preset is not None and preset.chunk is not None:
                data = C.create_string_buffer(preset.chunk, len(preset.chunk))
                index = 0 if preset.bank else 1
                dispatcher(effect_ptr, _EFF_SET_CHUNK, index, len(preset.chunk), data, 0.0)
            elif preset is not None and preset.values is not None:
                for index, value in enumerate(preset.values[: effect.num_params]):
                    set_parameter(effect_ptr, index, value)
            parameters: list[PluginParameter] = []
            for index in range(effect.num_params):
                buffer = C.create_string_buffer(256)
                dispatcher(effect_ptr, _EFF_GET_PARAM_NAME, index, 0, buffer, 0.0)
                name = buffer.value.decode("utf-8", "replace")
                value = float(get_parameter(effect_ptr, index))
                parameters.append(
                    PluginParameter(
                        id=index, name=name, value=value if math.isfinite(value) else None
                    )
                )
            if export is None:
                return parameters, None
            if export != "params":
                pointer = C.c_void_p()
                index = 0 if export == "bank_chunk" else 1
                size = dispatcher(effect_ptr, _EFF_GET_CHUNK, index, 0, C.byref(pointer), 0.0)
                if size <= 0 or not pointer.value:
                    raise load_failed(f"{module.name} returned no state chunk", path=str(module))
                return parameters, C.string_at(pointer.value, size)
            name = (preset.name if preset else "").encode("latin-1", "replace")[:27]
            values = [parameter.value or 0.0 for parameter in parameters]
            return parameters, name.ljust(28, b"\0") + struct.pack(f"<{len(values)}f", *values)
        finally:
            dispatcher(effect_ptr, _EFF_CLOSE, 0, 0, None, 0.0)


# ---- VST3 preset files -----------------------------------------------------


@dataclass(frozen=True, slots=True)
class Vst3Preset:
    class_id: bytes
    component: bytes
    controller: bytes | None


def parse_vstpreset(data: bytes) -> Vst3Preset:
    """Parse a ``.vstpreset``: header, class ID, then a chunk list with ``Comp``/``Cont``."""
    if len(data) < 48 or data[:4] != b"VST3":
        raise _preset_invalid("not a VST3 preset (missing VST3 header)")
    try:
        class_id = bytes.fromhex(data[8:40].decode("ascii"))
    except (UnicodeDecodeError, ValueError) as exc:
        raise _preset_invalid("the class ID is not hex") from exc
    list_offset = struct.unpack("<q", data[40:48])[0]
    if (
        list_offset < 48
        or list_offset + 8 > len(data)
        or data[list_offset : list_offset + 4] != b"List"
    ):
        raise _preset_invalid("missing chunk list")
    count = struct.unpack("<i", data[list_offset + 4 : list_offset + 8])[0]
    if count < 0 or list_offset + 8 + 20 * count > len(data):
        raise _preset_invalid("the chunk list is truncated")
    chunks: dict[bytes, bytes] = {}
    for index in range(count):
        entry = list_offset + 8 + 20 * index
        chunk_id = data[entry : entry + 4]
        if chunk_id not in (b"Comp", b"Cont"):
            continue
        offset, size = struct.unpack("<qq", data[entry + 4 : entry + 20])
        if offset < 0 or size < 0 or offset + size > len(data):
            raise _preset_invalid("a chunk lies outside the file")
        chunks[chunk_id] = data[offset : offset + size]
    if b"Comp" not in chunks:
        raise _preset_invalid("the preset has no component state")
    return Vst3Preset(class_id, chunks[b"Comp"], chunks.get(b"Cont"))
