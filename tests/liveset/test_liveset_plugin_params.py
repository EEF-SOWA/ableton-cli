from __future__ import annotations

import json
import plistlib
import sqlite3
import struct
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

import pytest
from live_set_builder import DeviceSpec, SetSpec, TrackSpec, read_live_set_xml

from ableton_cli.errors import AppError, ErrorCode, ExitCode
from ableton_cli.liveset.document import load_live_set
from ableton_cli.liveset.lint import lint_live_set
from ableton_cli.liveset.ops import plugin_params
from ableton_cli.liveset.ops.automation import AutomationScope, write_automation
from ableton_cli.liveset.ops.plugin_params import (
    configure_plugin_parameters,
    list_plugin_parameters,
    load_plugin_preset,
    plugin_identity,
    require_loadable_vst2,
)
from ableton_cli.liveset.plugin_scan import PluginParameter, parse_fxp, parse_vstpreset
from ableton_cli.liveset.plugins_db import vst3_module_path

UNSET_MANUAL = "0.1234567687"
SCANNED = [
    PluginParameter(id=0, name="MasterVol", value=0.7),
    PluginParameter(id=45, name="Fil Cutoff", value=0.5),
    PluginParameter(id=46, name="Fil Reso", value=0.25),
    PluginParameter(id=7, name="Band Used", item_count=2, value=1.0),
    PluginParameter(id=8, name="Dup"),
    PluginParameter(id=9, name="Dup"),
]
TRACK = AutomationScope("track", index=0)


def _slot(parent: ET.Element, tag: str, index: int, target_id: int) -> None:
    slot = ET.SubElement(parent, tag, Id=str(index))
    for name, value in (
        ("ParameterName", ""),
        ("ParameterId", "-1"),
        ("ParameterIdFlankBool", "false"),
        ("VisualIndex", "1073741823"),
    ):
        ET.SubElement(slot, name, Value=value)
    value = ET.SubElement(slot, "ParameterValue")
    ET.SubElement(value, "Manual", Value=UNSET_MANUAL if tag.endswith("Float") else "0")
    if tag == "PluginFloatParameter":
        controller_range = ET.SubElement(value, "MidiControllerRange")
        ET.SubElement(controller_range, "Min", Value="0")
        ET.SubElement(controller_range, "Max", Value="1")
    ET.SubElement(value, "AutomationTarget", Id=str(target_id))
    if tag == "PluginFloatParameter":
        ET.SubElement(value, "ModulationTarget", Id=str(target_id + 1))
        user_range = ET.SubElement(slot, "LastUserRange")
        ET.SubElement(user_range, "First", Value="Invalid")
        ET.SubElement(user_range, "Last", Value="Invalid")
    else:
        ET.SubElement(slot, "LastItemCount", Value="1")


def _add_slots(float_slots: int, enum_slots: int = 0):
    def mutate(root: ET.Element) -> None:
        device = root.find("LiveSet/Tracks/MidiTrack/DeviceChain/DeviceChain/Devices")[0]
        slots = ET.SubElement(device, "ParameterList")
        target_id = 5000
        for index in range(max(float_slots, enum_slots)):
            if index < float_slots:
                _slot(slots, "PluginFloatParameter", 2 * index, target_id)
            if index < enum_slots:
                _slot(slots, "PluginEnumParameter", 2 * index + 1, target_id + 2)
            target_id += 3
        info = device.find("PluginDesc")[0]
        if info.tag == "Vst3PluginInfo":
            uid = ET.SubElement(info, "Uid")
            for index, field in enumerate((1448301656, 1718835315, 1701999981, 0)):
                ET.SubElement(uid, f"Fields.{index}", Value=str(field))
        elif info.tag == "AuPluginInfo":
            for tag, code in (("ComponentType", b"aumu"), ("ComponentSubType", b"XfsX")):
                ET.SubElement(info, tag, Value=str(int.from_bytes(code, "big")))
            ET.SubElement(info, "ComponentManufacturer", Value="1481000274")
        root.find("LiveSet/NextPointeeId").set("Value", "9000")

    return mutate


def _set(live_set_factory, info_tag: str = "Vst3PluginInfo", *, enum_slots: int = 0) -> Path:
    tag = "AuPluginDevice" if info_tag == "AuPluginInfo" else "PluginDevice"
    spec = SetSpec(
        tracks=[
            TrackSpec(
                name="Synth",
                devices=[DeviceSpec(tag, plugin=(info_tag, "Serum"))],
            )
        ]
    )
    return live_set_factory(spec, mutate=_add_slots(4, enum_slots))


@pytest.fixture
def fake_scan(monkeypatch: pytest.MonkeyPatch) -> list[object]:
    calls: list[object] = []

    def scan(identity, db):
        calls.append((identity.format, db))
        return SCANNED

    monkeypatch.setattr(plugin_params, "scan_plugin", scan)
    return calls


def _slots(path: Path) -> list[ET.Element]:
    device = read_live_set_xml(path).find(
        "LiveSet/Tracks/MidiTrack/DeviceChain/DeviceChain/Devices"
    )[0]
    return list(device.find("ParameterList"))


def test_configure_fills_free_float_slots_in_order(live_set_factory, fake_scan) -> None:
    document = load_live_set(_set(live_set_factory))

    result = configure_plugin_parameters(
        document, TRACK, 0, ["Fil Cutoff", "0", "fil reso"], db=None
    )

    assert [entry["id"] for entry in result["added"]] == [45, 0, 46]
    assert [entry["visual_index"] for entry in result["added"]] == [0, 1, 2]
    assert result["added"][0]["target"] == "device.0.param.45"
    assert result["free_slots"] == {"float": 1, "enum": 0}
    assert result["device"] == {"index": 0, "format": "vst3", "name": "Serum"}
    slot = document.live_set.find(".//ParameterList")[0]
    assert slot.find("ParameterName").get("Value") == "Fil Cutoff"
    assert slot.find("ParameterValue/Manual").get("Value") == "0.5"
    assert slot.find("LastUserRange/First").get("Value") == "0"


def test_configure_skips_configured_parameters_and_continues_visual_order(
    live_set_factory, fake_scan
) -> None:
    document = load_live_set(_set(live_set_factory))
    configure_plugin_parameters(document, TRACK, 0, ["MasterVol"], db=None)

    result = configure_plugin_parameters(document, TRACK, 0, ["MasterVol", "Fil Reso"], db=None)

    assert [entry["name"] for entry in result["added"]] == ["Fil Reso"]
    assert result["added"][0]["visual_index"] == 1
    assert [entry["id"] for entry in result["already_configured"]] == [0]


def test_au_choice_parameters_use_enum_slots(live_set_factory, fake_scan) -> None:
    document = load_live_set(_set(live_set_factory, "AuPluginInfo", enum_slots=2))

    result = configure_plugin_parameters(document, TRACK, 0, ["Band Used", "MasterVol"], db=None)

    assert [entry["kind"] for entry in result["added"]] == ["enum", "float"]
    enum_slot = document.live_set.find(".//PluginEnumParameter")
    assert enum_slot.find("LastItemCount").get("Value") == "2"
    assert enum_slot.find("ParameterValue/Manual").get("Value") == "1"
    assert result["free_slots"] == {"float": 3, "enum": 1}


@pytest.mark.parametrize(
    ("selectors", "message"),
    [
        (["Nope"], "no automatable parameter 'Nope'"),
        (["Dup"], "ambiguous"),
        (["0", "45", "46", "8", "9"], "no free float parameter slot"),
    ],
)
def test_configure_rejects_bad_selectors(
    live_set_factory, fake_scan, selectors: list[str], message: str
) -> None:
    document = load_live_set(_set(live_set_factory))

    with pytest.raises(AppError, match=message):
        configure_plugin_parameters(document, TRACK, 0, selectors, db=None)


def test_non_plugin_device_is_rejected(live_set_factory, fake_scan) -> None:
    spec = SetSpec(tracks=[TrackSpec(devices=[DeviceSpec("Eq8")])])
    document = load_live_set(live_set_factory(spec))

    with pytest.raises(AppError, match="is a Eq8, not a plug-in"):
        list_plugin_parameters(document, TRACK, 0, available=False, db=None)


def test_params_lists_configured_slots_and_available_parameters(
    live_set_factory, fake_scan
) -> None:
    document = load_live_set(_set(live_set_factory))
    configure_plugin_parameters(document, TRACK, 0, ["Fil Cutoff", "MasterVol"], db=None)

    plain = list_plugin_parameters(document, TRACK, 0, available=False, db=None)
    scanned = list_plugin_parameters(document, TRACK, 0, available=True, db=Path("x.db"))

    assert [entry["name"] for entry in plain["configured"]] == ["Fil Cutoff", "MasterVol"]
    assert plain["available"] is None
    assert scanned["available"][0] == {
        "id": 0,
        "name": "MasterVol",
        "item_count": None,
        "value": 0.7,
        "configured": True,
    }
    assert fake_scan == [("vst3", None), ("vst3", Path("x.db"))]


def test_automation_targets_a_configured_plugin_parameter(live_set_factory, fake_scan) -> None:
    document = load_live_set(_set(live_set_factory))
    configure_plugin_parameters(document, TRACK, 0, ["Fil Cutoff"], db=None)

    result = write_automation(
        document, TRACK, "device.0.param.45", [{"time": 0, "value": 0.2}, {"time": 4, "value": 1}]
    )

    assert result["parameter"] == "Fil Cutoff"
    envelope = document.live_set.find(".//AutomationEnvelope/EnvelopeTarget/PointeeId")
    assert envelope.get("Value") == "5000"
    with pytest.raises(AppError, match="plug-in parameter 46 is not configured"):
        write_automation(document, TRACK, "device.0.param.46", [{"time": 0, "value": 0.2}])


def test_vst2_parameter_bank_values_come_from_the_set(live_set_factory) -> None:
    values = (0.25, 0.75)

    def mutate(root: ET.Element) -> None:
        info = root.find(".//VstPluginInfo")
        for tag, value in (("Path", "/Library/Audio/Plug-Ins/VST/Synth.vst"), ("UniqueId", "42")):
            ET.SubElement(info, tag, Value=value)
        preset = ET.SubElement(ET.SubElement(info, "Preset"), "VstPreset", Id="0")
        ET.SubElement(preset, "Type", Value=str(int.from_bytes(b"FxBk", "big")))
        ET.SubElement(preset, "ParameterCount", Value="2")
        ET.SubElement(preset, "ByteOrder", Value="2")
        buffer = ET.SubElement(preset, "Buffer")
        buffer.text = (b"name".ljust(28, b"\0") + struct.pack("<2f", *values)).hex().upper()

    spec = SetSpec(
        tracks=[TrackSpec(devices=[DeviceSpec("PluginDevice", plugin=("VstPluginInfo", "Synth"))])]
    )
    document = load_live_set(live_set_factory(spec, mutate=mutate))
    device = document.live_set.find(".//PluginDevice")

    identity = plugin_identity(document, device)

    assert identity.format == "vst2"
    assert identity.unique_id == 42
    assert identity.values == values
    assert identity.state is None


def test_cli_configure_writes_a_lint_clean_set(
    runner, cli_app, live_set_factory, fake_scan, tmp_path: Path
) -> None:
    out = tmp_path / "configured.als"

    result = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "set",
            "plugins",
            "configure",
            "--path",
            str(_set(live_set_factory)),
            "--out",
            str(out),
            "--track-index",
            "0",
            "--device-index",
            "0",
            "--parameter",
            "Fil Cutoff",
        ],
    )
    payload = json.loads(result.stdout)

    assert result.exit_code == 0, result.stdout
    assert payload["result"]["added"][0]["id"] == 45
    assert _slots(out)[0].find("ParameterId").get("Value") == "45"
    assert lint_live_set(load_live_set(out))["error_count"] == 0


def test_vst3_module_path_matches_the_class_id(tmp_path: Path) -> None:
    db = tmp_path / "Live-plugins-1.db"
    conn = sqlite3.connect(db)
    conn.executescript(
        """
        CREATE TABLE plugins (plugin_id INTEGER PRIMARY KEY, module_id INTEGER,
            dev_identifier TEXT);
        CREATE TABLE plugin_modules (module_id INTEGER PRIMARY KEY, path TEXT);
        INSERT INTO plugin_modules VALUES (1, '/Library/Audio/Plug-Ins/VST3/Serum.vst3');
        INSERT INTO plugins VALUES
            (1, 1, 'device:vst3:instr:56535458-6673-5873-6572-756d00000000');
        """
    )
    conn.commit()
    conn.close()
    class_id = bytes.fromhex("56535458667358736572756d00000000")

    assert vst3_module_path(db, class_id) == Path("/Library/Audio/Plug-Ins/VST3/Serum.vst3")
    assert vst3_module_path(db, bytes(16)) is None


# ---- preset files ---------------------------------------------------------------

CLASS_HEX = "56535458667358736572756d00000000"


def _vstpreset(class_hex: str, comp: bytes, cont: bytes | None = None) -> bytes:
    data = bytearray(b"VST3" + struct.pack("<i", 1) + class_hex.encode() + bytes(8))
    entries = [(b"Comp", len(data), len(comp))]
    data += comp
    if cont is not None:
        entries.append((b"Cont", len(data), len(cont)))
        data += cont
    entries.append((b"Info", 2**63 - 1, 2**63 - 1))  # never read: only Comp/Cont are
    data[40:48] = struct.pack("<q", len(data))
    data += b"List" + struct.pack("<i", len(entries))
    for chunk_id, offset, size in entries:
        data += chunk_id + struct.pack("<qq", offset, size)
    return bytes(data)


def _fxp(magic: bytes, unique_id: int = 42, count: int = 0, name: bytes = b"") -> bytes:
    return (
        b"CcnK"
        + struct.pack(">i", 0)
        + magic
        + struct.pack(">iiii", 1, unique_id, 1, count)
        + name.ljust(28, b"\0")
    )


def _bank(program: bytes, unique_id: int = 42) -> bytes:
    return _fxp(b"FxBk", unique_id, 1).ljust(156, b"\0") + program


def _preset_error(call, *args) -> str:
    with pytest.raises(AppError) as error:
        call(*args)
    assert error.value.error_code == ErrorCode.INVALID_ARGUMENT
    return error.value.message.removeprefix("Invalid plug-in preset: ")


def test_parse_vstpreset_reads_chunks_and_skips_other_entries() -> None:
    parsed = parse_vstpreset(_vstpreset(CLASS_HEX, b"COMP", b"ct"))

    assert parsed.class_id == bytes.fromhex(CLASS_HEX)
    assert (parsed.component, parsed.controller) == (b"COMP", b"ct")
    assert parse_vstpreset(_vstpreset(CLASS_HEX, b"COMP")).controller is None


@pytest.mark.parametrize("offset", [-1, 0, 47, 10**6, 2**63 - 1])
def test_parse_vstpreset_rejects_a_list_offset_outside_the_file(offset: int) -> None:
    data = bytearray(_vstpreset(CLASS_HEX, b"COMP"))
    data[40:48] = struct.pack("<q", offset)

    assert _preset_error(parse_vstpreset, bytes(data)) == "missing chunk list"


def test_parse_vstpreset_rejects_truncated_lists_and_outside_chunks() -> None:
    good = _vstpreset(CLASS_HEX, b"COMP")
    entries = len(good) - 2 * 20
    assert _preset_error(parse_vstpreset, good[:-1]) == "the chunk list is truncated"
    for count in (-1, 2**31 - 1):
        data = bytearray(good)
        data[entries - 4 : entries] = struct.pack("<i", count)
        assert _preset_error(parse_vstpreset, bytes(data)) == "the chunk list is truncated"
    for offset, size in ((-1, 4), (48, -1), (48, 2**40), (2**63 - 1, 1)):
        data = bytearray(good)
        data[entries + 4 : entries + 20] = struct.pack("<qq", offset, size)
        assert _preset_error(parse_vstpreset, bytes(data)) == "a chunk lies outside the file"


def test_parse_fxp_reads_programs_banks_and_wrapped_program_chunks() -> None:
    values = parse_fxp(_fxp(b"FxCk", count=2, name=b"Init") + struct.pack(">2f", 0.5, 0.25))
    bank = parse_fxp(_fxp(b"FBCh").ljust(156, b"\0") + struct.pack(">i", 2) + b"ab")
    program = _fxp(b"FPCh", name=b"Pad") + struct.pack(">i", 1) + b"z"
    wrapped = parse_fxp(_bank(program))

    assert (values.name, values.values) == ("Init", (0.5, 0.25))
    assert (bank.chunk, bank.bank) == (b"ab", True)
    assert (wrapped.name, wrapped.chunk, wrapped.bank, wrapped.values) == ("Pad", b"z", False, None)
    assert parse_fxp(_bank(_fxp(b"FxCk", count=1) + struct.pack(">f", 0.5))).values == (0.5,)


@pytest.mark.parametrize(
    ("data", "message"),
    [
        (b"nope", "not a VST2 preset (missing CcnK header)"),
        (_fxp(b"FBCh").ljust(100, b"\0"), "the preset chunk is shorter than its size"),
        (_fxp(b"FxCk", count=9) + bytes(8), "the preset is shorter than its parameter count"),
        (_bank(_bank(_fxp(b"FxCk"))), "unsupported VST2 preset type b'FxBk'"),
        (_bank(_fxp(b"FBCh").ljust(160, b"\0")), "unsupported VST2 preset type b'FBCh'"),
    ],
)
def test_parse_fxp_rejects_malformed_presets(data: bytes, message: str) -> None:
    assert _preset_error(parse_fxp, data) == message


# ---- loading presets into the set ---------------------------------------------


def _configure(document, ids: list[str]) -> None:
    configure_plugin_parameters(document, TRACK, 0, ids, db=None)


def _vst3_preset_set(live_set_factory) -> Path:
    def mutate(root: ET.Element) -> None:
        _add_slots(4)(root)
        info = root.find(".//Vst3PluginInfo")
        preset = ET.SubElement(ET.SubElement(info, "Preset"), "Vst3Preset", Id="0")
        ET.SubElement(preset, "ProcessorState").text = "\n\t\t\tAA\n\t\t"
        ET.SubElement(preset, "ControllerState")
        ET.SubElement(preset, "Name", Value="Old")

    spec = SetSpec(
        tracks=[TrackSpec(devices=[DeviceSpec("PluginDevice", plugin=("Vst3PluginInfo", "Serum"))])]
    )
    return live_set_factory(spec, mutate=mutate)


def test_load_vst3_preset_writes_both_states_and_the_name(live_set_factory, tmp_path: Path) -> None:
    document = load_live_set(_vst3_preset_set(live_set_factory))
    preset = tmp_path / "Bright Lead.vstpreset"
    preset.write_bytes(_vstpreset(CLASS_HEX, b"COMP", b"ct"))

    result = load_plugin_preset(document, TRACK, 0, preset)

    state = document.live_set.find(".//Vst3Preset")
    assert result["updated_parameters"] == 0
    assert state.find("ProcessorState").text == "\n\t\t\t434F4D50\n\t\t"
    assert state.find("ControllerState").text == "\n6374"
    assert state.find("Name").get("Value") == "Bright Lead"


def test_load_preset_rejects_mismatched_and_missing_files_without_writing(
    live_set_factory, tmp_path: Path
) -> None:
    path = _vst3_preset_set(live_set_factory)
    document = load_live_set(path)
    other = tmp_path / "other.vstpreset"
    other.write_bytes(_vstpreset("0" * 32, b"COMP"))
    before = ET.tostring(document.root)

    with pytest.raises(AppError, match="belongs to another VST3 plug-in"):
        load_plugin_preset(document, TRACK, 0, other)
    with pytest.raises(AppError, match="Preset file not found"):
        load_plugin_preset(document, TRACK, 0, tmp_path / "missing.vstpreset")

    assert ET.tostring(document.root) == before


def _vst2_set(live_set_factory, kind: bytes) -> Path:
    def mutate(root: ET.Element) -> None:
        _add_slots(4)(root)
        info = root.find(".//VstPluginInfo")
        for tag, value in (("Path", "/Library/Audio/Plug-Ins/VST/Synth.vst"), ("UniqueId", "42")):
            ET.SubElement(info, tag, Value=value)
        preset = ET.SubElement(ET.SubElement(info, "Preset"), "VstPreset", Id="0")
        ET.SubElement(preset, "Type", Value=str(int.from_bytes(kind, "big")))
        ET.SubElement(preset, "ParameterCount", Value="0")
        ET.SubElement(preset, "ByteOrder", Value="1")
        ET.SubElement(preset, "Buffer").text = "00"
        ET.SubElement(preset, "Name", Value="Old")

    spec = SetSpec(
        tracks=[TrackSpec(devices=[DeviceSpec("PluginDevice", plugin=("VstPluginInfo", "Synth"))])]
    )
    return live_set_factory(spec, mutate=mutate)


@pytest.fixture
def fake_vst2(monkeypatch: pytest.MonkeyPatch) -> list[tuple[str, object]]:
    calls: list[tuple[str, object]] = []

    def loadable(module, db):
        calls.append(("checked", module))

    def preset_state(module, unique_id, preset, *, export):
        calls.append((export, preset))
        return (b"STATE", SCANNED[:3])

    monkeypatch.setattr(plugin_params, "require_loadable_vst2", loadable)
    monkeypatch.setattr(plugin_params, "vst2_preset_state", preset_state)
    return calls


@pytest.mark.parametrize(
    ("kind", "export"),
    [(b"FBCh", "bank_chunk"), (b"FPCh", "program_chunk"), (b"FxBk", "params")],
)
def test_load_vst2_preset_exports_the_set_s_state_kind(
    live_set_factory, fake_scan, fake_vst2, tmp_path: Path, kind: bytes, export: str
) -> None:
    document = load_live_set(_vst2_set(live_set_factory, kind))
    _configure(document, ["Fil Cutoff"])
    preset = tmp_path / "Pad.fxp"
    program = _fxp(b"FPCh", name=b"Pad") + struct.pack(">i", 1) + b"z"
    preset.write_bytes(_bank(program))

    result = load_plugin_preset(document, TRACK, 0, preset)

    vst_preset = document.live_set.find(".//VstPreset")
    assert fake_vst2[0] == ("checked", Path("/Library/Audio/Plug-Ins/VST/Synth.vst"))
    assert fake_vst2[1][0] == export
    assert fake_vst2[1][1].chunk == b"z"
    assert vst_preset.find("Buffer").text == "5354415445"
    assert vst_preset.find("Name").get("Value") == "Pad"
    rewritten = export == "params"
    assert vst_preset.find("ByteOrder").get("Value") == ("2" if rewritten else "1")
    assert vst_preset.find("ParameterCount").get("Value") == ("3" if rewritten else "0")
    assert result["updated_parameters"] == 1


def test_load_vst2_preset_rejects_another_plugin(
    live_set_factory, fake_vst2, tmp_path: Path
) -> None:
    document = load_live_set(_vst2_set(live_set_factory, b"FBCh"))
    preset = tmp_path / "other.fxp"
    preset.write_bytes(_fxp(b"FxCk", unique_id=7) + bytes(4))

    with pytest.raises(AppError, match="belongs to another VST2 plug-in"):
        load_plugin_preset(document, TRACK, 0, preset)
    assert fake_vst2 == []


def test_load_au_preset_checks_codes_and_refreshes_manual_values(
    live_set_factory, fake_scan, monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    def mutate(root: ET.Element) -> None:
        _add_slots(2, 2)(root)
        info = root.find(".//AuPluginInfo")
        preset = ET.SubElement(ET.SubElement(info, "Preset"), "AuPreset", Id="0")
        ET.SubElement(preset, "Buffer").text = "\n\t\t00\n\t"

    spec = SetSpec(
        tracks=[TrackSpec(devices=[DeviceSpec("AuPluginDevice", plugin=("AuPluginInfo", "Dyn"))])]
    )
    document = load_live_set(live_set_factory(spec, mutate=mutate))
    _configure(document, ["Band Used", "MasterVol"])
    codes = (int.from_bytes(b"aumu", "big"), int.from_bytes(b"XfsX", "big"), 1481000274)
    changed = [PluginParameter(id=7, name="Band Used", item_count=2, value=0.0)]
    changed.append(PluginParameter(id=0, name="MasterVol", value=0.25))
    monkeypatch.setattr(plugin_params, "au_preset_state", lambda *_: (bytes(41), changed))
    wrong = tmp_path / "wrong.aupreset"
    wrong.write_bytes(plistlib.dumps({"type": 1, "subtype": 2, "manufacturer": 4}))
    right = tmp_path / "Right.aupreset"
    keys = ("type", "subtype", "manufacturer")
    right.write_bytes(plistlib.dumps(dict(zip(keys, codes, strict=True))))

    with pytest.raises(AppError, match=r"another Audio Unit \(\(1, 2, 4\)\)"):
        load_plugin_preset(document, TRACK, 0, wrong)
    result = load_plugin_preset(document, TRACK, 0, right)

    assert result["updated_parameters"] == 2
    assert document.live_set.find(".//AuPreset/Buffer").text == (
        "\n\t\t" + "00" * 40 + "\n\t\t00\n\t"
    )
    manual = {
        slot.find("ParameterName").get("Value"): slot.find("ParameterValue/Manual").get("Value")
        for slot in document.live_set.find(".//ParameterList")
        if slot.find("ParameterId").get("Value") != "-1"
    }
    assert manual == {"Band Used": "0", "MasterVol": "0.25"}


def test_cli_preset_loads_a_vst3_preset(runner, cli_app, live_set_factory, tmp_path: Path) -> None:
    out = tmp_path / "loaded.als"
    preset = tmp_path / "Lead.vstpreset"
    preset.write_bytes(_vstpreset(CLASS_HEX, b"COMP"))

    result = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "set",
            "plugins",
            "preset",
            "--path",
            str(_vst3_preset_set(live_set_factory)),
            "--out",
            str(out),
            "--track-index",
            "0",
            "--device-index",
            "0",
            "--preset",
            str(preset),
        ],
    )

    assert result.exit_code == 0, result.stdout
    assert json.loads(result.stdout)["result"]["preset"] == str(preset)
    state = read_live_set_xml(out).find(".//Vst3Preset/ProcessorState")
    assert state.text.strip() == "434F4D50"


# ---- validation -------------------------------------------------------------------


@pytest.mark.skipif(sys.platform != "darwin", reason="plug-ins load on macOS only")
def test_vst2_modules_outside_plugin_folders_are_refused(tmp_path: Path) -> None:
    bundle = tmp_path / "Evil.vst"
    bundle.mkdir()
    plain = tmp_path / "Evil.dylib"
    plain.write_bytes(b"")

    def db(name: str, path: Path | None) -> Path:
        location = tmp_path / name
        conn = sqlite3.connect(location)
        conn.execute("CREATE TABLE plugin_modules (module_id INTEGER PRIMARY KEY, path TEXT)")
        if path is not None:
            conn.execute("INSERT INTO plugin_modules VALUES (1, ?)", (str(path.resolve()),))
        conn.commit()
        conn.close()
        return location

    with pytest.raises(AppError) as error:
        require_loadable_vst2(bundle, db("empty.db", None))
    assert error.value.error_code == ErrorCode.PLUGIN_LOAD_FAILED
    assert error.value.exit_code == ExitCode.EXECUTION_FAILED
    require_loadable_vst2(bundle, db("known.db", bundle))
    with pytest.raises(AppError, match="VST2 plug-in not found"):
        require_loadable_vst2(tmp_path / "Missing.vst", db("missing.db", bundle))
    with pytest.raises(AppError, match="Refusing to load"):
        require_loadable_vst2(plain, db("plain.db", plain))


def test_negative_vst2_parameter_count_is_a_schema_error(live_set_factory) -> None:
    def mutate(root: ET.Element) -> None:
        info = root.find(".//VstPluginInfo")
        for tag, value in (("Path", "/x/Synth.vst"), ("UniqueId", "42")):
            ET.SubElement(info, tag, Value=value)
        preset = ET.SubElement(ET.SubElement(info, "Preset"), "VstPreset", Id="0")
        ET.SubElement(preset, "Type", Value="0")
        ET.SubElement(preset, "ParameterCount", Value="-1")
        ET.SubElement(preset, "Buffer").text = "00"

    spec = SetSpec(
        tracks=[TrackSpec(devices=[DeviceSpec("PluginDevice", plugin=("VstPluginInfo", "Synth"))])]
    )
    document = load_live_set(live_set_factory(spec, mutate=mutate))

    with pytest.raises(AppError, match="ParameterCount is negative") as error:
        plugin_identity(document, document.live_set.find(".//PluginDevice"))
    assert error.value.error_code == ErrorCode.SET_SCHEMA_UNSUPPORTED


def test_unicode_digits_are_names_and_bad_targets(live_set_factory, fake_scan) -> None:
    document = load_live_set(_set(live_set_factory))
    _configure(document, ["Fil Cutoff"])

    with pytest.raises(AppError, match="no automatable parameter '²'"):
        _configure(document, ["²"])
    for target, message in (
        ("device.0.param.²", "plug-in parameter ID must be a number, got '²'"),
        ("device.².Volume", "unknown target 'device.².Volume'"),
        ("send.²", "unknown target 'send.²'"),
    ):
        with pytest.raises(AppError) as error:
            write_automation(document, TRACK, target, [{"time": 0, "value": 0.2}])
        assert error.value.error_code == ErrorCode.INVALID_ARGUMENT
        assert error.value.message == message


def test_malformed_slot_ids_are_schema_errors(live_set_factory, fake_scan) -> None:
    document = load_live_set(_set(live_set_factory))
    document.live_set.find(".//ParameterList")[0].find("ParameterId").set("Value", "x")

    with pytest.raises(AppError, match="ParameterId is not a number") as error:
        list_plugin_parameters(document, TRACK, 0, available=False, db=None)
    assert error.value.error_code == ErrorCode.SET_SCHEMA_UNSUPPORTED


def test_running_out_of_slots_leaves_the_set_untouched(live_set_factory, fake_scan) -> None:
    document = load_live_set(_set(live_set_factory))
    before = ET.tostring(document.root)

    with pytest.raises(AppError, match="no free float parameter slot"):
        _configure(document, ["0", "45", "46", "8", "9"])
    assert ET.tostring(document.root) == before
