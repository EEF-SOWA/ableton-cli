from __future__ import annotations

import json
import sqlite3
from pathlib import Path

import pytest

from ableton_cli.errors import AppError
from ableton_cli.liveset.plugins_db import list_scanned_plugins


def _create_plugin_db(path: Path) -> Path:
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        CREATE TABLE plugin_modules (
            module_id INTEGER PRIMARY KEY AUTOINCREMENT,
            path TEXT,
            arch INTEGER DEFAULT 0,
            processor INTEGER DEFAULT 0,
            scanstate INTEGER DEFAULT 0,
            fingerprint TEXT
        );
        CREATE TABLE plugins (
            plugin_id INTEGER PRIMARY KEY AUTOINCREMENT,
            module_id INTEGER DEFAULT 0,
            dev_identifier TEXT,
            name TEXT,
            vendor TEXT,
            version TEXT,
            sdk_version TEXT,
            flags INTEGER DEFAULT 0,
            scanstate INTEGER DEFAULT 0,
            subcategories TEXT,
            enabled INTEGER DEFAULT 0
        );
        INSERT INTO plugin_modules (module_id, path, arch, scanstate)
        VALUES
            (1, '/Library/Audio/Plug-Ins/VST3/Pro-Q 3.vst3', 2, 1),
            (2, '/Library/Audio/Plug-Ins/VST/Micro.vst', 2, 1),
            (3, '/Library/Audio/Plug-Ins/Components/Valhalla.component', 2, 1);
        INSERT INTO plugins (
            plugin_id, module_id, dev_identifier, name, vendor,
            version, scanstate, subcategories, enabled
        )
        VALUES
            (1, 1, 'device:vst3:audiofx:abc', 'Pro-Q 3', 'FabFilter', '3.24', 1, 'EQ', 1),
            (2, 2, 'device:vst:audiofx:123', 'Micro', 'FabFilter', '1.0', 1, 'Filter', 0),
            (3, 3, 'device:au:audiofx:xyz', 'ValhallaVintageVerb',
             'Valhalla DSP', '4.0', 1, 'Reverb', 1);
        """
    )
    conn.commit()
    conn.close()
    return path


def test_list_scanned_plugins_filters_format_query_and_disabled(tmp_path: Path) -> None:
    db = _create_plugin_db(tmp_path / "Live-plugins-1.db")

    enabled_only = list_scanned_plugins(db)
    assert enabled_only["count"] == 2
    assert [p["name"] for p in enabled_only["plugins"]] == ["Pro-Q 3", "ValhallaVintageVerb"]

    all_plugins = list_scanned_plugins(db, include_disabled=True)
    assert all_plugins["count"] == 3

    vst3_only = list_scanned_plugins(db, fmt="vst3", include_disabled=True)
    assert [p["name"] for p in vst3_only["plugins"]] == ["Pro-Q 3"]

    queried = list_scanned_plugins(db, query="valhalla")
    assert [p["format"] for p in queried["plugins"]] == ["au"]

    with pytest.raises(AppError):
        list_scanned_plugins(db, fmt="clap")


def test_set_plugins_list_cli(runner, cli_app, tmp_path: Path) -> None:
    db = _create_plugin_db(tmp_path / "Live-plugins-1.db")
    result = runner.invoke(
        cli_app,
        ["--output", "json", "set", "plugins", "list", "--db", str(db), "--format", "vst3"],
    )
    assert result.exit_code == 0, result.stdout
    payload = json.loads(result.stdout)
    assert payload["ok"] is True
    assert payload["result"]["count"] == 1
    assert payload["result"]["plugins"][0]["name"] == "Pro-Q 3"
