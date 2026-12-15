from __future__ import annotations

import json
import xml.etree.ElementTree as ET
from pathlib import Path

import pytest
from live_set_builder import DeviceSpec, SetSpec, TrackSpec, read_live_set_xml

from ableton_cli.errors import AppError, ErrorCode
from ableton_cli.liveset.document import load_live_set
from ableton_cli.liveset.lint import lint_live_set
from ableton_cli.liveset.ops.automation import AutomationScope
from ableton_cli.liveset.ops.modulators import LFO_PATCH, map_lfo

LFO_TRACK = AutomationScope("track", index=0)
TARGET_TRACK = AutomationScope("track", index=1)


def _prepare(root: ET.Element) -> None:
    for mixer in root.iter("Mixer"):
        for parameter in (mixer.find("Volume"), mixer.find("Pan")):
            parameter.insert(0, ET.Element("LomId", Value="0"))
    lfo = root.find("LiveSet/Tracks/MidiTrack/DeviceChain/DeviceChain/Devices/MxDeviceAudioEffect")
    file_ref = ET.SubElement(
        ET.SubElement(ET.SubElement(ET.SubElement(lfo, "PatchSlot"), "Value"), "MxPatchRef"),
        "FileRef",
    )
    ET.SubElement(file_ref, "RelativePath", Value=LFO_PATCH)
    ET.SubElement(ET.SubElement(lfo, "IdRefList"), "IdRefList")
    ET.SubElement(root.find("LiveSet"), "LomIdView", Value="7")


def _set(live_set_factory) -> Path:
    spec = SetSpec(
        tracks=[
            TrackSpec(name="Mod", devices=[DeviceSpec("MxDeviceAudioEffect")]),
            TrackSpec(id=11, name="Target", tag="AudioTrack"),
        ]
    )
    return live_set_factory(spec, mutate=_prepare)


def _refs(root: ET.Element) -> list[tuple[str, str, str, str]]:
    refs = root.find(".//MxDeviceAudioEffect/IdRefList/IdRefList")
    return [
        (
            ref.get("Id"),
            ref.find("Name").get("Value"),
            ref.find("LomId").get("Value"),
            ref.find("Property").get("Value"),
        )
        for ref in refs
    ]


def _lom_id(root: ET.Element, track: int, tag: str) -> str:
    tracks = list(root.find("LiveSet/Tracks"))
    return tracks[track].find(f"DeviceChain/Mixer/{tag}/LomId").get("Value")


def test_map_writes_slot_refs_and_a_new_lom_id(live_set_factory) -> None:
    document = load_live_set(_set(live_set_factory))

    result = map_lfo(document, LFO_TRACK, 0, 2, TARGET_TRACK, "mixer.volume")

    assert result["parameter"] == "Volume"
    assert result["replaced"] is False
    assert _lom_id(document.root, 1, "Volume") == "8"
    assert _refs(document.root) == [
        ("0", "obj-23::obj-1.1::obj-16::obj-5", "8", "id"),
        ("1", "obj-23::obj-1.1::obj-16::obj-130", "8", ""),
        ("2", "obj-23::obj-1.1::obj-10", "8", ""),
        ("3", "obj-23::obj-1.1::obj-5", "0", ""),
    ]


def test_remapping_a_slot_replaces_only_its_refs(live_set_factory) -> None:
    document = load_live_set(_set(live_set_factory))
    map_lfo(document, LFO_TRACK, 0, 1, TARGET_TRACK, "mixer.volume")
    map_lfo(document, LFO_TRACK, 0, 8, TARGET_TRACK, "mixer.volume")

    result = map_lfo(document, LFO_TRACK, 0, 1, TARGET_TRACK, "mixer.pan")

    assert result["replaced"] is True
    refs = _refs(document.root)
    assert [ref[0] for ref in refs] == [str(index) for index in range(8)]
    assert {ref[1].split("::")[0] for ref in refs[:4]} == {"obj-23"}
    assert refs[4][1:3] == ("obj-7.1::obj-16::obj-5", _lom_id(document.root, 1, "Pan"))
    assert refs[0][2] == _lom_id(document.root, 1, "Volume") == "8"


def test_map_rejects_a_device_that_is_not_the_lfo(live_set_factory) -> None:
    spec = SetSpec(tracks=[TrackSpec(devices=[DeviceSpec("Compressor2")])])
    document = load_live_set(live_set_factory(spec))

    with pytest.raises(AppError) as error:
        map_lfo(document, LFO_TRACK, 0, 1, LFO_TRACK, "mixer.volume")

    assert error.value.error_code == ErrorCode.INVALID_ARGUMENT
    assert "not Live's built-in LFO" in error.value.message


def test_cli_map_writes_a_lint_clean_set(runner, cli_app, live_set_factory, tmp_path: Path) -> None:
    out = tmp_path / "mapped.als"

    result = runner.invoke(
        cli_app,
        [
            "--output",
            "json",
            "set",
            "modulator",
            "map",
            "--path",
            str(_set(live_set_factory)),
            "--out",
            str(out),
            "--track-index",
            "0",
            "--device-index",
            "0",
            "--slot",
            "7",
            "--target",
            "mixer.pan",
            "--target-track-index",
            "1",
        ],
    )
    payload = json.loads(result.stdout)

    assert result.exit_code == 0, result.stdout
    assert payload["result"]["target_scope"] == {"kind": "track", "index": 1, "name": "Target"}
    assert _refs(read_live_set_xml(out))[0][1] == "obj-23::obj-8.1::obj-16::obj-5"
    assert lint_live_set(load_live_set(out))["error_count"] == 0


def _plugin_target_set(live_set_factory, *, pan_lom: str = "0") -> Path:
    def mutate(root: ET.Element) -> None:
        _prepare(root)
        target = list(root.find("LiveSet/Tracks"))[1]
        target.find("DeviceChain/Mixer/Pan/LomId").set("Value", pan_lom)
        chain = ET.SubElement(target.find("DeviceChain"), "DeviceChain")
        ET.SubElement(chain, "DevicesListWrapper", LomId="20")
        device = ET.SubElement(ET.SubElement(chain, "Devices"), "PluginDevice", Id="0")
        slot = ET.SubElement(ET.SubElement(device, "ParameterList"), "PluginFloatParameter", Id="0")
        ET.SubElement(slot, "ParameterName", Value="Cutoff")
        ET.SubElement(slot, "ParameterId", Value="45")
        value = ET.SubElement(slot, "ParameterValue")
        ET.SubElement(value, "LomId", Value="0")
        ET.SubElement(value, "Manual", Value="0.5")
        value_range = ET.SubElement(value, "MidiControllerRange")
        ET.SubElement(value_range, "Min", Value="0")
        ET.SubElement(value_range, "Max", Value="1")
        ET.SubElement(value, "AutomationTarget", Id="5000")
        ET.SubElement(value, "ModulationTarget", Id="5001")

    spec = SetSpec(
        tracks=[
            TrackSpec(name="Mod", devices=[DeviceSpec("MxDeviceAudioEffect")]),
            TrackSpec(id=11, name="Target", tag="AudioTrack"),
        ]
    )
    return live_set_factory(spec, mutate=mutate)


def test_map_targets_a_plugin_parameter_past_list_wrapper_lom_ids(live_set_factory) -> None:
    document = load_live_set(_plugin_target_set(live_set_factory))

    result = map_lfo(document, LFO_TRACK, 0, 3, TARGET_TRACK, "device.0.param.45")

    assert result["parameter"] == "Cutoff"
    lom = document.root.find(".//PluginFloatParameter/ParameterValue/LomId")
    assert lom.get("Value") == "21"
    assert [ref[2] for ref in _refs(document.root)] == ["21", "21", "21", "0"]


def test_map_reuses_an_existing_lom_id(live_set_factory) -> None:
    document = load_live_set(_plugin_target_set(live_set_factory, pan_lom="5"))

    map_lfo(document, LFO_TRACK, 0, 1, TARGET_TRACK, "mixer.pan")

    assert _lom_id(document.root, 1, "Pan") == "5"
    assert _refs(document.root)[0][2] == "5"


def test_map_rejects_malformed_lom_ids_without_writing(live_set_factory) -> None:
    document = load_live_set(_plugin_target_set(live_set_factory, pan_lom="x"))
    before = ET.tostring(document.root)

    with pytest.raises(AppError, match="Pan/LomId is not a number") as error:
        map_lfo(document, LFO_TRACK, 0, 1, TARGET_TRACK, "mixer.pan")

    assert error.value.error_code == ErrorCode.SET_SCHEMA_UNSUPPORTED
    assert ET.tostring(document.root) == before
