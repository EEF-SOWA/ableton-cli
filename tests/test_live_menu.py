from __future__ import annotations

import json
from types import SimpleNamespace

import pytest

from ableton_cli.errors import AppError, ExitCode
from ableton_cli.live_menu import (
    click_menu,
    clip_to_midi,
    freeze_track,
    group_tracks,
    ungroup_track,
)

# Kick, Snare and Hat headers; a click lands on the name strip near each header's top.
_HEADERS = "W|0|0|1500|900\nR|Kick|100|100|100|60\nR|Snare|100|160|100|60\nR|Hat|100|220|100|60\n"


@pytest.fixture(autouse=True)
def _macos(monkeypatch: pytest.MonkeyPatch) -> None:
    # Swap the module's sys: setting sys.platform itself breaks platformdirs on Windows.
    monkeypatch.setattr("ableton_cli.live_menu.sys", SimpleNamespace(platform="darwin"))
    monkeypatch.setattr("ableton_cli.live_dialog.sys", SimpleNamespace(platform="darwin"))


def _no_wait(_seconds: float) -> None:
    return None


def _no_click(_points: list[tuple[float, float]]) -> None:
    return None


class _FakeLive:
    """The track list and flags a live-menu command reads from the Remote Script client."""

    def __init__(self, names: list[str], *, frozen_on_poll: int = 1) -> None:
        self.names = list(names)
        self.grouped: set[str] = set()
        self.foldable: set[str] = set()
        self.frozen_on_poll = frozen_on_poll
        self.polls = 0
        self.shown: list[str] = []
        self.selected: list[tuple[object, object]] = []
        self.focused: list[str] = []

    def group(self, first: int, last: int) -> None:
        members = self.names[first : last + 1]
        group_name = f"{len(members)} Tracks"
        self.names.insert(first, group_name)
        self.foldable.add(group_name)
        self.grouped.update(members)

    def tracks_list(self) -> dict[str, object]:
        return {"tracks": [{"index": i, "name": n} for i, n in enumerate(self.names)]}

    def view_show(self, view: str) -> dict[str, object]:
        self.shown.append(view)
        return {"view": view}

    def view_select(self, track_ref: object = None, clip: object = None, **_: object) -> dict:
        self.selected.append((track_ref, clip))
        return {}

    def lom_call(self, target: dict[str, object], method: str, args: list[object]) -> dict:
        assert (target["kind"], method) == ("application", "focus_view")
        self.focused.append(str(args[0]))
        return {}

    def lom_get(self, target: dict[str, object]) -> dict[str, object]:
        self.polls += 1
        name = self.names[int(target["track"])]
        values = {
            "is_grouped": name in self.grouped,
            "is_foldable": name in self.foldable,
            "is_frozen": self.polls >= self.frozen_on_poll,
        }
        return {"target": target, "values": values}


def _live(client: _FakeLive, *, headers: str = _HEADERS, scripts: list[str] | None = None):
    """Answer the AppleScript calls: menu checks, header rows, and the Group Tracks click."""

    def osascript(script: str) -> str:
        if scripts is not None:
            scripts.append(script)
        if "get enabled of" in script:
            return "true"
        if "rows of outline 1" in script:
            return headers
        if 'click menu item "Group Tracks"' in script:
            client.group(1, 2)
        return ""

    return osascript


def test_group_clicks_the_first_and_last_header_then_reports_the_members() -> None:
    client = _FakeLive(["Kick", "Snare", "Hat"])
    clicks: list[list[tuple[float, float]]] = []
    scripts: list[str] = []

    result = group_tracks(
        client, 1, 2, osascript=_live(client, scripts=scripts), click=clicks.append, sleep=_no_wait
    )

    assert clicks == [[(150.0, 168.0), (150.0, 228.0)]]
    assert any('click menu item "Group Tracks"' in s for s in scripts)
    assert result == {"group_track": 1, "grouped": [2, 3], "track_count": 4}


def test_group_succeeds_when_live_renumbers_auto_named_tracks() -> None:
    class _RenumberingLive(_FakeLive):
        def group(self, _first: int, _last: int) -> None:
            # Live shifts N-MIDI -> (N+1)-MIDI when inserting the Group track at `first`.
            self.names[0:2] = ["8-MIDI", "9-MIDI"]
            self.names.insert(0, "7-Group")
            self.foldable.add("7-Group")
            self.grouped.update(["8-MIDI", "9-MIDI"])

    client = _RenumberingLive(["7-MIDI", "8-MIDI"])
    headers = "W|0|0|1500|900\nR|7-MIDI|100|100|100|60\nR|8-MIDI|100|160|100|60\n"
    result = group_tracks(
        client,
        0,
        1,
        osascript=_live(client, headers=headers),
        click=lambda _pts: None,
        sleep=_no_wait,
    )
    assert result == {"group_track": 0, "grouped": [1, 2], "track_count": 3}


@pytest.mark.parametrize(
    "headers",
    [
        # The window ends above the Hat header.
        "W|0|0|1500|200\nR|Kick|100|100|100|60\nR|Snare|100|160|100|60\nR|Hat|100|220|100|60\n",
        # Live shows no row for Hat.
        "W|0|0|1500|900\nR|Kick|100|100|100|60\nR|Snare|100|160|100|60\n",
    ],
)
def test_group_fails_clearly_when_a_header_is_not_visible(headers: str) -> None:
    client = _FakeLive(["Kick", "Snare", "Hat"])
    clicks: list[list[tuple[float, float]]] = []

    with pytest.raises(AppError) as exc:
        group_tracks(
            client,
            1,
            2,
            osascript=_live(client, headers=headers),
            click=clicks.append,
            sleep=_no_wait,
        )

    assert "not visible in Live: Hat" in exc.value.message
    assert clicks == []


def test_group_rejects_a_bad_range_and_duplicate_names() -> None:
    client = _FakeLive(["Kick", "Snare", "Hat"])
    # Never let a validation miss reach the real mouse: click is a no-op here.
    for first, last in ((0, 5), (2, 1)):
        with pytest.raises(AppError) as exc:
            group_tracks(
                client, first, last, osascript=_live(client), click=_no_click, sleep=_no_wait
            )
        assert "not in the set" in exc.value.message

    duplicates = _FakeLive(["Pad", "Pad", "Lead"])
    with pytest.raises(AppError) as exc:
        group_tracks(duplicates, 0, 1, osascript=_live(duplicates), click=_no_click, sleep=_no_wait)
    assert "unique names" in exc.value.message


def test_ungroup_refuses_a_track_that_is_not_a_group() -> None:
    client = _FakeLive(["Kick"])

    with pytest.raises(AppError) as exc:
        ungroup_track(client, 0, osascript=_live(client), click=_no_click, sleep=_no_wait)

    assert "not a group track" in exc.value.message


def test_freeze_waits_until_live_reports_the_track_frozen() -> None:
    client = _FakeLive(["Kick"], frozen_on_poll=2)

    clicks: list[list[tuple[float, float]]] = []
    result = freeze_track(client, 0, osascript=_live(client), click=clicks.append, sleep=_no_wait)

    assert result == {"track": 0, "frozen": True}
    assert client.polls == 2
    assert len(clicks) == 1  # the header is clicked so the menu acts on this track


def test_click_menu_refuses_a_disabled_item() -> None:
    scripts: list[str] = []

    def disabled(script: str) -> str:
        scripts.append(script)
        return "false"

    with pytest.raises(AppError) as exc:
        click_menu("Edit", "Group Tracks", disabled)

    assert "not available" in exc.value.message
    assert not any("click menu item" in s for s in scripts)


def test_to_midi_rejects_an_unknown_kind() -> None:
    client = _FakeLive(["Audio"])

    with pytest.raises(AppError) as exc:
        clip_to_midi(client, "bogus", 0, 0, osascript=_live(client), sleep=_no_wait)

    assert "kind must be one of" in exc.value.message
    assert client.selected == []


def test_bounce_without_yes_exits_with_invalid_argument(runner, cli_app) -> None:
    result = runner.invoke(cli_app, ["--output", "json", "live-menu", "bounce", "0"])

    assert result.exit_code == ExitCode.INVALID_ARGUMENT.value
    payload = json.loads(result.stdout)
    assert payload["ok"] is False
    assert payload["error"]["code"] == "INVALID_ARGUMENT"


def test_group_out_of_range_exits_with_invalid_argument(runner, cli_app, monkeypatch) -> None:
    from ableton_cli.commands import live_menu

    monkeypatch.setattr(live_menu, "get_client", lambda ctx: _FakeLive(["Kick", "Snare"]))

    result = runner.invoke(cli_app, ["--output", "json", "live-menu", "group", "0", "5"])

    assert result.exit_code == ExitCode.INVALID_ARGUMENT.value, result.stdout
    assert json.loads(result.stdout)["error"]["code"] == "INVALID_ARGUMENT"


def test_freeze_closes_lives_refusal_and_reports_it() -> None:
    from ableton_cli import live_menu

    clicked: list[str] = []
    state = {"dialog": 'T|Track "A" cannot be frozen because it has no audio output.\nB|OK\n'}

    def osascript(script: str) -> str:
        if "get enabled of" in script:
            return "true"
        if 'description is "OK"' in script:
            clicked.append("OK")
            state["dialog"] = ""
            return ""
        if "static text" in script:
            return state["dialog"]
        if "row" in script or "header" in script:
            return "W|0|0|1500|900\nR|A|100|100|100|60\n"
        return ""

    class Client:
        def tracks_list(self) -> dict[str, object]:
            return {"tracks": [{"index": 0, "name": "A"}]}

        def view_show(self, _view: str) -> dict[str, object]:
            return {}

        def view_select(self, **_kw: object) -> dict[str, object]:
            return {}

        def lom_get(self, _target: dict[str, object]) -> dict[str, object]:
            raise AssertionError("Live is blocked by the dialog; it must not be called")

    with pytest.raises(AppError) as exc:
        live_menu.freeze_track(
            Client(), 0, osascript=osascript, click=lambda _p: None, sleep=lambda _s: None
        )
    assert "cannot be frozen" in exc.value.message
    assert clicked == ["OK"]


def test_freeze_leaves_lives_progress_window_alone(monkeypatch: pytest.MonkeyPatch) -> None:
    from ableton_cli import live_menu

    clicked: list[str] = []
    client = _FakeLive(["A"], frozen_on_poll=3)
    base = _live(client, headers="W|0|0|1500|900\nR|A|100|100|100|60\n")

    def osascript(script: str) -> str:
        if 'description is "Cancel"' in script:
            clicked.append("Cancel")
            return ""
        if "static text" in script:
            return "B|Cancel\n"  # the freeze progress window: no text, one Cancel button
        return base(script)

    result = live_menu.freeze_track(client, 0, osascript=osascript, click=_no_click, sleep=_no_wait)

    assert result == {"track": 0, "frozen": True}
    assert clicked == []


def test_header_points_strip_lives_state_suffixes() -> None:
    from ableton_cli.live_menu import header_points

    rows = (
        "W|0|0|1500|900\nR|Cover Vox, Frozen|100|100|100|60\nR|Orig, Deactivated|200|100|100|60\n"
    )

    points = header_points(["Cover Vox", "Orig"], lambda _s: rows)

    assert set(points) == {"Cover Vox", "Orig"}


def test_header_points_preserves_pipe_in_track_names() -> None:
    from ableton_cli.live_menu import header_points

    rows = "W|0|0|1500|900\nR|Vox | Lead|100|100|100|60\nR|Bus | A | B, Frozen|200|100|100|60\n"

    points = header_points(["Vox | Lead", "Bus | A | B"], lambda _s: rows)

    assert points == {"Vox | Lead": (150.0, 108.0), "Bus | A | B": (250.0, 108.0)}


def test_activate_escapes_applescript_quotes_and_backslashes() -> None:
    from ableton_cli.live_menu import activate

    scripts: list[str] = []
    activate(scripts.append, app='Ableton "Live" \\ 12')

    assert scripts == ['tell application "Ableton \\"Live\\" \\\\ 12" to activate']


@pytest.mark.parametrize(
    "argv",
    [
        ["live-menu", "group", "0", "1"],
        ["live-menu", "ungroup", "0"],
        ["live-menu", "freeze", "0"],
        ["live-menu", "unfreeze", "0"],
        ["live-menu", "flatten", "0", "--yes"],
        ["live-menu", "bounce", "0", "--yes"],
        ["live-menu", "to-midi", "melody", "0", "0"],
        ["live-menu", "run", "Edit", "Undo"],
    ],
)
def test_live_menu_mutating_commands_respect_read_only(runner, cli_app, argv: list[str]) -> None:
    result = runner.invoke(cli_app, ["--read-only", "--output", "json", *argv])

    assert result.exit_code == ExitCode.EXECUTION_FAILED.value, result.stdout
    payload = json.loads(result.stdout)
    assert payload["ok"] is False
    assert payload["error"]["code"] == "READ_ONLY_VIOLATION"


def test_headless_menu_skips_activate_and_pointer_clicks() -> None:
    from ableton_cli import live_menu

    client = _FakeLive(["A", "A"], frozen_on_poll=1)
    scripts: list[str] = []
    clicks: list[object] = []

    def osascript(script: str) -> str:
        scripts.append(script)
        if "get enabled" in script:
            return "true"
        return ""

    res = live_menu.freeze_track(
        client, 1, headless=True, osascript=osascript, click=clicks.append, sleep=_no_wait
    )
    assert res == {"track": 1, "frozen": True}
    assert clicks == []
    assert not any("to activate" in s for s in scripts)
    assert any('click menu item "Freeze Track"' in s for s in scripts)

    run_res = live_menu.run_menu_item(
        client,
        "Edit",
        "Undo",
        track=0,
        headless=True,
        osascript=osascript,
        click=clicks.append,
        sleep=_no_wait,
    )
    assert run_res["menu"] == "Edit"
    assert clicks == []
    assert not any("to activate" in s for s in scripts)


def test_headless_group_allows_single_track_and_rejects_multi_track() -> None:
    from ableton_cli import live_menu

    client = _FakeLive(["A", "B"])
    scripts: list[str] = []

    def osascript(script: str) -> str:
        scripts.append(script)
        if "get enabled" in script:
            return "true"
        if 'click menu item "Group Tracks"' in script:
            client.group(0, 0)
        return ""

    res = live_menu.group_tracks(
        client, 0, 0, headless=True, osascript=osascript, click=_no_click, sleep=_no_wait
    )
    assert res == {"group_track": 0, "grouped": [1], "track_count": 3}
    assert not any("to activate" in s for s in scripts)

    with pytest.raises(AppError) as exc:
        live_menu.group_tracks(
            client, 0, 1, headless=True, osascript=osascript, click=_no_click, sleep=_no_wait
        )
    assert exc.value.error_code == "INVALID_ARGUMENT"
    assert "set group create" in (exc.value.hint or "")


def test_unfreeze_and_flatten_track_commands(runner, cli_app) -> None:
    from ableton_cli.live_menu import flatten_track, unfreeze_track

    class _FrozenLive(_FakeLive):
        def lom_get(self, target: dict[str, object]) -> dict[str, object]:
            self.polls += 1
            # Poll 1 is the pre-check; poll 2 is still frozen; poll 3 finishes.
            return {"target": target, "values": {"is_frozen": self.polls < 3}}

    client = _FrozenLive(["Kick"])
    scripts: list[str] = []
    unfrozen = unfreeze_track(
        client, 0, osascript=_live(client, scripts=scripts), click=_no_click, sleep=_no_wait
    )
    assert unfrozen == {"track": 0, "frozen": False}
    assert any('click menu item "Unfreeze Track"' in s for s in scripts)
    assert client.polls == 3

    scripts.clear()
    client.polls = 0
    flattened = flatten_track(
        client, 0, osascript=_live(client, scripts=scripts), click=_no_click, sleep=_no_wait
    )
    assert flattened == {"track": 0, "flattened": True, "dialog": None}
    assert any('click menu item "Flatten"' in s for s in scripts)
    assert client.polls == 3

    now = [0.0]

    def tick(seconds: float) -> None:
        now[0] += seconds

    stuck = _FakeLive(["Kick"], frozen_on_poll=0)
    pending = flatten_track(
        stuck,
        0,
        osascript=_live(stuck),
        click=_no_click,
        sleep=tick,
        wait_seconds=1.0,
        clock=lambda: now[0],
    )
    assert pending == {"track": 0, "flattened": False, "note": "Live is still flattening"}
    assert stuck.polls == 3  # 1 pre-check + two 0.5 s polls for wait_seconds=1.0

    res = runner.invoke(cli_app, ["--output", "json", "live-menu", "flatten", "0"])
    assert res.exit_code == ExitCode.INVALID_ARGUMENT.value
    assert json.loads(res.stdout)["error"]["code"] == "INVALID_ARGUMENT"


def test_flatten_and_unfreeze_reject_unfrozen_track_before_touching_ui() -> None:
    from ableton_cli.live_menu import flatten_track, unfreeze_track

    client = _FakeLive(["Kick"], frozen_on_poll=99)
    scripts: list[str] = []
    clicks: list[list[tuple[float, float]]] = []

    for fn in (flatten_track, unfreeze_track):
        with pytest.raises(AppError) as exc:
            fn(client, 0, osascript=_live(client, scripts=scripts), click=clicks.append)
        assert exc.value.exit_code == ExitCode.INVALID_ARGUMENT
        assert "not frozen" in exc.value.message
    assert scripts == []
    assert clicks == []


def test_flatten_bounces_in_place_when_live_has_no_flatten_item() -> None:
    from ableton_cli.live_menu import flatten_track

    client = _FakeLive(["Kick"], frozen_on_poll=0)
    answer = _live(client)
    scripts: list[str] = []

    def live_without_flatten(script: str) -> str:
        scripts.append(script)
        return "false" if 'exists menu item "Flatten"' in script else answer(script)

    result = flatten_track(
        client, 0, osascript=live_without_flatten, click=_no_click, sleep=_no_wait
    )
    assert result == {
        "track": 0,
        "flattened": True,
        "dialog": None,
        "via": "Bounce Track in Place",
    }
    clicks = [s for s in scripts if "click menu item" in s]
    assert len(clicks) == 1 and 'menu item "Bounce Track in Place"' in clicks[0]


def test_flatten_counts_slow_polls_against_wall_clock_deadline() -> None:
    from ableton_cli.live_menu import flatten_track

    now = [0.0]

    class _SlowFrozen(_FakeLive):
        def lom_get(self, target: dict[str, object]) -> dict[str, object]:
            self.polls += 1
            if self.polls > 1:
                now[0] += 20.0  # each post-click poll blocks Live for 20 s
            return {"target": target, "values": {"is_frozen": True}}

    client = _SlowFrozen(["Kick"])
    result = flatten_track(
        client,
        0,
        osascript=_live(client),
        click=_no_click,
        sleep=_no_wait,
        wait_seconds=30.0,
        clock=lambda: now[0],
    )
    assert result == {"track": 0, "flattened": False, "note": "Live is still flattening"}
    assert client.polls == 3  # 1 pre-check + 2 slow polls (40 s >= 30 s)


def test_global_yes_confirms_live_menu_and_live_set_commands(
    runner, cli_app, monkeypatch: pytest.MonkeyPatch
) -> None:
    from ableton_cli.commands import live_menu as live_menu_cmd
    from ableton_cli.commands import live_set as live_set_cmd

    monkeypatch.setattr(live_menu_cmd, "get_client", lambda _ctx: _FakeLive(["Kick"]))
    monkeypatch.setattr(
        live_menu_cmd, "flatten_track", lambda _c, t: {"track": t, "flattened": True}
    )
    monkeypatch.setattr(live_menu_cmd, "bounce_track", lambda _c, t: {"track": t, "bounced": True})
    monkeypatch.setattr(
        live_menu_cmd,
        "run_menu_item",
        lambda _c, menu, item, track, yes: {
            "menu": menu,
            "item": item,
            "track": track,
            "yes": yes,
        },
    )
    monkeypatch.setattr(live_set_cmd, "open_set", lambda _p, unsaved: {"opened": True})
    monkeypatch.setattr(live_set_cmd, "restart_set", lambda **_kw: {"restarted": True})

    for argv, expected_key in (
        (["live-menu", "flatten", "0"], "flattened"),
        (["live-menu", "bounce", "0"], "bounced"),
        (["live-menu", "run", "Edit", "Flatten", "--track", "0"], "yes"),
        (["live-set", "open", "/tmp/Song.als", "--unsaved", "discard"], "opened"),
        (["live-set", "restart"], "restarted"),
    ):
        res = runner.invoke(cli_app, ["--output", "json", "--require-confirmation", "--yes", *argv])
        assert res.exit_code == 0, res.stdout
        payload = json.loads(res.stdout)
        assert payload["ok"] is True
        assert payload["result"][expected_key] is True
