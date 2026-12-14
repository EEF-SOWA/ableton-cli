from __future__ import annotations

import json
import sqlite3
import struct
import xml.etree.ElementTree as ET
from pathlib import Path

import pytest
from live_set_builder import DeviceSpec, SetSpec, TrackSpec, read_live_set_xml

from ableton_cli.errors import AppError
from ableton_cli.liveset.document import load_live_set
from ableton_cli.liveset.lint import lint_live_set
from ableton_cli.liveset.ops import plugin_params
from ableton_cli.liveset.ops.automation import AutomationScope, write_automation
from ableton_cli.liveset.ops.plugin_params import (
    configure_plugin_parameters,
    list_plugin_parameters,
    plugin_identity,
)
from ableton_cli.liveset.plugin_scan import PluginParameter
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
