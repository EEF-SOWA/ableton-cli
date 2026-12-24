"""Live features the script API lacks (group tracks, freeze, bounce, MIDI conversion), done
through Live's own menus (macOS only).

The target is selected through the Remote Script first. Grouping needs Live's own track
selection, which the API cannot make: Live 12 exposes the session track headers as
accessibility rows, so their screen positions are read and real mouse clicks (click the
first, Shift-click the last) select the range. That brings Live to the front and moves
the pointer for a moment. The terminal needs Accessibility permission.
"""

from __future__ import annotations

import ctypes
import ctypes.util
import re
import sys
import time
from collections.abc import Callable
from typing import Any

from .errors import AppError, ErrorCode, ExitCode
from .live_dialog import (
    PROCESS_NAME,
    LiveDialog,
    _agent_desktop,
    _escape_applescript_string,
    _is_assistive_denied,
    _osascript,
    click_button,
    find_ref,
    read_live_dialog,
    snapshot_tree,
)
from .live_restart import DEFAULT_APP

Point = tuple[float, float]

_TO_MIDI = {
    "slice": "Slice to New MIDI Track",
    "melody": "Convert Melody to New MIDI Track",
    "harmony": "Convert Harmony to New MIDI Track",
    "drums": "Convert Drums to New MIDI Track",
}


def _fail(message: str, hint: str, code: ErrorCode = ErrorCode.INTERNAL_ERROR) -> AppError:
    # Argument errors exit 2; Live-side failures exit 20 like live_restart's.
    invalid = code == ErrorCode.INVALID_ARGUMENT
    return AppError(
        error_code=code,
        message=message,
        hint=hint,
        exit_code=ExitCode.INVALID_ARGUMENT if invalid else ExitCode.EXECUTION_FAILED,
    )


def _ui_failed(error: OSError) -> AppError:
    return _fail(
        f"Could not use Live's window: {error}",
        "Check that Live is running and the terminal has Accessibility permission.",
    )


def _menu_item(menu: str, item: str) -> str:
    return (
        f'menu item "{item}" of menu 1 of menu bar item "{menu}" of menu bar 1 '
        f'of process "{PROCESS_NAME}"'
    )


def menu_enabled(menu: str, item: str, osascript: Callable[[str], str] = _osascript) -> bool:
    script = f'tell application "System Events" to get enabled of {_menu_item(menu, item)}'
    try:
        return osascript(script).strip() == "true"
    except OSError as error:
        if _is_assistive_denied(error):
            raise
        return False


def click_menu(
    menu: str,
    item: str,
    osascript: Callable[[str], str] = _osascript,
    desktop: Callable[[list[str]], dict[str, Any]] = _agent_desktop,
) -> None:
    try:
        if not menu_enabled(menu, item, osascript):
            raise _fail(
                f"Live's {menu} > {item} is not available for this selection",
                "Check the target in Live; the menu item is greyed out.",
            )
        try:
            osascript(f'tell application "System Events" to click {_menu_item(menu, item)}')
        except AppError as error:
            if error.error_code == ErrorCode.TIMEOUT:
                error.hint = (
                    "The click may have gone through. Check Live before running this again."
                )
                error.details = {**error.details, "click_state_unknown": True}
            raise
    except OSError as error:
        if not _is_assistive_denied(error):
            raise _ui_failed(error) from error
        try:
            _click_menu_accessibility(menu, item, desktop)
        except OSError as fallback_error:
            raise _ui_failed(fallback_error) from fallback_error


def _click_menu_accessibility(
    menu: str, item: str, desktop: Callable[[list[str]], dict[str, Any]]
) -> None:
    """Open the menu bar item, then press the menu item; both are found by name."""
    menu_ref = find_ref(snapshot_tree("menubar", desktop), menu)
    if menu_ref is None:
        raise _fail(
            f"Live has no menu named {menu!r}",
            "Run live-menu list without a menu to see them.",
            ErrorCode.INVALID_ARGUMENT,
        )
    desktop(["click", menu_ref])
    item_ref = find_ref(snapshot_tree("menu", desktop), item)
    if item_ref is None:
        raise _fail(
            f"Live's {menu} > {item} is not in the open menu",
            "Check the name with live-menu list.",
        )
    try:
        desktop(["click", item_ref])
    except OSError as error:
        raise _fail(
            f"Live's {menu} > {item} could not be clicked",
            f"{error}. Check the item is enabled in Live.",
        ) from error


def activate(osascript: Callable[[str], str] = _osascript, app: str = DEFAULT_APP) -> None:
    script = f'tell application "{_escape_applescript_string(app)}" to activate'
    try:
        osascript(script)
    except OSError as error:
        raise _ui_failed(error) from error


# Live appends a track's state to the header title: "Cover Vox, Frozen", "Orig Vox, Deactivated"
_HEADER_STATES = (", Frozen", ", Deactivated")


def _header_name(title: str) -> str:
    for suffix in _HEADER_STATES:
        title = title.removesuffix(suffix)
    return title


def header_points(
    names: list[str], osascript: Callable[[str], str] = _osascript
) -> dict[str, Point]:
    """Screen points inside the session track headers with these names (visible ones only).

    Needs the osascript Accessibility grant: agent-desktop does not expose the headers.
    """
    script = f"""
tell application "System Events" to tell process "{PROCESS_NAME}"
  set w to window 1
  set {{wx, wy}} to position of w
  set {{ww, wh}} to size of w
  set out to "W|" & wx & "|" & wy & "|" & ww & "|" & wh & linefeed
  repeat with r in rows of outline 1 of group "Session" of group 1 of w
    set {{x, y}} to position of r
    set {{rw, rh}} to size of r
    set out to out & "R|" & (title of r as text) & "|" & x & "|" & y
    set out to out & "|" & rw & "|" & rh & linefeed
  end repeat
  return out
end tell
"""
    window = (0.0, 0.0, 0.0, 0.0)
    points: dict[str, Point] = {}
    for line in osascript(script).splitlines():
        if line.startswith("W|"):
            parts = line.split("|")
            window = tuple(float(v) for v in parts[1:5])  # type: ignore[assignment]
        elif line.startswith("R|"):
            # Split from the right so a '|' inside a track name is preserved.
            parts = line[2:].rsplit("|", 4)
            if len(parts) == 5 and _header_name(parts[0]) in names:
                x, y, w, h = (float(v) for v in parts[1:])
                # A little below the top edge: the name strip, which selects the track.
                px, py = x + w / 2, y + min(8.0, h / 2)
                wx, wy, ww, wh = window
                if wx <= px <= wx + ww and wy <= py <= wy + wh:
                    points[_header_name(parts[0])] = (px, py)
    return points


def post_clicks(points: list[Point], sleep: Callable[[float], None] = time.sleep) -> None:
    """Click the first point, then Shift-click the rest, with real mouse events."""
    cg = ctypes.cdll.LoadLibrary(ctypes.util.find_library("ApplicationServices"))

    class _Point(ctypes.Structure):
        _fields_ = [("x", ctypes.c_double), ("y", ctypes.c_double)]

    cg.CGEventCreateMouseEvent.restype = ctypes.c_void_p
    cg.CGEventCreateMouseEvent.argtypes = [
        ctypes.c_void_p,
        ctypes.c_uint32,
        _Point,
        ctypes.c_uint32,
    ]
    cg.CGEventSetFlags.argtypes = [ctypes.c_void_p, ctypes.c_uint64]
    cg.CGEventPost.argtypes = [ctypes.c_uint32, ctypes.c_void_p]
    cg.CFRelease.argtypes = [ctypes.c_void_p]
    shift = 0x20000
    for index, (x, y) in enumerate(points):
        for kind in (1, 2):  # left mouse down, up
            event = cg.CGEventCreateMouseEvent(None, kind, _Point(x, y), 0)
            cg.CGEventSetFlags(event, shift if index else 0)
            cg.CGEventPost(0, event)
            cg.CFRelease(event)
            sleep(0.05)
        sleep(0.2)


def _raise_if_refused(dialog: LiveDialog | None, osascript: Callable[[str], str]) -> None:
    """Live answers a menu command it cannot do with a one-button warning that blocks it
    (and the Remote Script) until closed: close it and report its text."""
    # the freeze progress window also has one button (Cancel) and no text: pressing it cancels
    refused = dialog is not None and len(dialog.buttons) == 1 and dialog.buttons[0] != "Cancel"
    if refused and dialog.message:
        click_button(dialog.buttons[0], osascript)
        raise _fail(f"Live refused: {dialog.message}", "Fix what Live says, then try again.")


def _dialog_after_click(osascript: Callable[[str], str]) -> dict[str, Any]:
    """Result fields for the dialog Live shows after a menu click; a refusal raises.

    An unreadable window is not an error here: the click is done, and an error would invite a
    retry that bounces or converts twice."""
    try:
        dialog = read_live_dialog(osascript, strict=True)
    except AppError as error:
        return {
            "dialog": None,
            "dialog_state_unknown": True,
            "note": (
                f"The menu item was clicked, but Live's window could not be read "
                f"({error.message}). Check Live before running this again."
            ),
        }
    _raise_if_refused(dialog, osascript)
    return {"dialog": dialog.to_dict() if dialog else None}


def _require_macos() -> None:
    if sys.platform != "darwin":
        raise _fail("live-menu needs macOS", "Use Live's menus directly.", ErrorCode.UNSUPPORTED_OS)


def _index_ref(index: int) -> dict[str, Any]:
    return {"mode": "index", "index": index}


def _track_names(client: Any) -> list[str]:
    return [str(t["name"]) for t in client.tracks_list()["tracks"]]


_APPLICATION_TARGET = {
    "kind": "application",
    **dict.fromkeys(
        ("track", "clip", "scene", "track_ref", "device_ref", "chain", "note", "parameter", "index")
    ),
}


def _select_clip(client: Any, track: int, clip: int, sleep: Callable[[float], None]) -> None:
    """Select the clip and give the clip view keyboard focus: with focus elsewhere (a track
    header click, another view) Live greys out the Convert items for a selected clip."""
    client.view_select(track_ref=_index_ref(track), clip=clip)
    client.lom_call(_APPLICATION_TARGET, "focus_view", ["Detail/Clip"])
    sleep(0.3)


def _select_track(
    client: Any,
    track: int,
    names: list[str],
    *,
    clip: int | None = None,
    headless: bool = False,
    osascript: Callable[[str], str],
    click: Callable[[list[Point]], None],
    sleep: Callable[[float], None],
) -> None:
    """Make Live's menus act on this track: click its session header, like a user would.

    In headless mode, skip activating Live and clicking screen coordinates: rely on Remote
    Script ``view_select`` instead.
    """
    if not 0 <= track < len(names):
        raise _fail(
            f"track {track} is not in the set",
            "Use an index from tracks list.",
            ErrorCode.INVALID_ARGUMENT,
        )
    if headless:
        client.view_show("session")
        client.view_select(track_ref=_index_ref(track))
        sleep(0.3)
        if clip is not None:
            _select_clip(client, track, clip, sleep)
        return
    if names.count(names[track]) > 1:
        # Headers are found by name; a duplicate could land the click on the other track.
        raise _fail(
            f"Track names must be unique to pick the right header: {names[track]!r}",
            "Rename the duplicate tracks first.",
            ErrorCode.INVALID_ARGUMENT,
        )
    client.view_show("session")
    client.view_select(track_ref=_index_ref(track))
    activate(osascript)
    sleep(0.4)
    try:
        points = header_points([names[track]], osascript)
    except OSError as error:
        if not _is_assistive_denied(error):
            raise _ui_failed(error) from error
        # shortcut: trusts view_select to move the highlight, upgrade once headers are readable
        points = None
    if points is not None:
        if names[track] not in points:
            raise _fail("The track header is not visible", "Scroll Live to show it.")
        click([points[names[track]]])
        sleep(0.3)
    if clip is not None:
        _select_clip(client, track, clip, sleep)  # the clip last: menus act on it


def group_tracks(
    client: Any,
    first: int,
    last: int,
    *,
    headless: bool = False,
    osascript: Callable[[str], str] = _osascript,
    click: Callable[[list[Point]], None] = post_clicks,
    sleep: Callable[[float], None] = time.sleep,
) -> dict[str, Any]:
    """Group the tracks first..last (a contiguous range) with Edit > Group Tracks."""
    _require_macos()
    names = _track_names(client)
    if not 0 <= first <= last < len(names):
        raise _fail(
            f"tracks {first}..{last} are not in the set",
            "Use indexes from tracks list.",
            ErrorCode.INVALID_ARGUMENT,
        )
    wanted = names[first : last + 1]
    if headless:
        if first != last:
            raise _fail(
                "live-menu group with multiple tracks requires foreground header clicks and "
                "cannot run in --headless mode",
                "Use offline 'ableton-cli set group create --path <set.als> --out <new.als> ...' "
                "or re-run without --headless.",
                ErrorCode.INVALID_ARGUMENT,
            )
        client.view_show("session")
        client.view_select(track_ref=_index_ref(first))
        sleep(0.3)
        click_menu("Edit", "Group Tracks", osascript)
        sleep(0.8)
    else:
        if len(set(wanted)) != len(wanted) or any(names.count(n) > 1 for n in wanted):
            raise _fail(
                "The tracks to group need unique names",
                "Rename duplicates first.",
                ErrorCode.INVALID_ARGUMENT,
            )
        client.view_show("session")
        client.view_select(track_ref=_index_ref(first))  # makes Live scroll to it
        activate(osascript)
        sleep(0.4)
        try:
            points = header_points([wanted[0], wanted[-1]], osascript)
        except OSError as error:
            if not _is_assistive_denied(error):
                raise _ui_failed(error) from error
            raise _fail(
                "Grouping needs to click track headers, which needs Accessibility permission",
                "Give the terminal Accessibility permission, or select the tracks in Live and use "
                "live-menu run Edit 'Group Tracks'.",
            ) from error
        missing = [n for n in (wanted[0], wanted[-1]) if n not in points]
        if missing:
            raise _fail(
                f"Track headers not visible in Live: {', '.join(missing)}",
                "Scroll Live's Session View so both tracks show, or group fewer tracks.",
            )
        click([points[wanted[0]]] if first == last else [points[wanted[0]], points[wanted[-1]]])
        sleep(0.3)
        click_menu("Edit", "Group Tracks", osascript)
        sleep(0.8)
    after = _track_names(client)
    if len(after) != len(names) + 1 or not client.lom_get({"kind": "track", "track": first})[
        "values"
    ].get("is_foldable"):
        raise _fail(
            "Live did not group the tracks as asked",
            "Check Live's selection and undo if something else was grouped.",
        )
    grouped = [
        i
        for i in range(first + 1, last + 2)
        if client.lom_get({"kind": "track", "track": i})["values"].get("is_grouped")
    ]
    if len(grouped) != len(wanted):
        raise _fail(
            "Live did not group the tracks as asked",
            "Check Live's selection and undo if something else was grouped.",
        )
    return {"group_track": first, "grouped": grouped, "track_count": len(after)}


def ungroup_track(
    client: Any,
    track: int,
    *,
    headless: bool = False,
    osascript: Callable[[str], str] = _osascript,
    click: Callable[[list[Point]], None] = post_clicks,
    sleep: Callable[[float], None] = time.sleep,
) -> dict[str, Any]:
    _require_macos()
    names = _track_names(client)
    if not 0 <= track < len(names):
        raise _fail(
            f"track {track} is not in the set",
            "Use an index from tracks list.",
            ErrorCode.INVALID_ARGUMENT,
        )
    if not client.lom_get({"kind": "track", "track": track})["values"].get("is_foldable"):
        raise _fail(
            f"Track {track} is not a group track",
            "Ungroup a group track.",
            ErrorCode.INVALID_ARGUMENT,
        )
    _select_track(
        client, track, names, headless=headless, osascript=osascript, click=click, sleep=sleep
    )
    click_menu("Edit", "Ungroup Tracks", osascript)
    sleep(0.8)
    return {"ungrouped": track, "track_count": len(_track_names(client))}


def _select_frozen_track(
    client: Any,
    track: int,
    *,
    headless: bool = False,
    osascript: Callable[[str], str],
    click: Callable[[list[Point]], None],
    sleep: Callable[[float], None],
) -> None:
    names = _track_names(client)
    if not 0 <= track < len(names):
        raise _fail(
            f"track {track} is not in the set",
            "Use an index from tracks list.",
            ErrorCode.INVALID_ARGUMENT,
        )
    if not client.lom_get({"kind": "track", "track": track})["values"].get("is_frozen"):
        raise _fail(
            f"Track {track} is not frozen",
            "Freeze the track first.",
            ErrorCode.INVALID_ARGUMENT,
        )
    _select_track(
        client, track, names, headless=headless, osascript=osascript, click=click, sleep=sleep
    )


def _wait_frozen(
    client: Any,
    track: int,
    *,
    want_frozen: bool,
    osascript: Callable[[str], str],
    sleep: Callable[[float], None],
    wait_seconds: float,
    clock: Callable[[], float],
) -> bool:
    # A wall-clock deadline: osascript and lom_get can each block for seconds while Live works.
    deadline = clock() + wait_seconds
    while True:
        sleep(0.5)
        # Best-effort read: Live answers slowly while it renders.
        _raise_if_refused(read_live_dialog(osascript), osascript)
        is_frozen = bool(
            client.lom_get({"kind": "track", "track": track})["values"].get("is_frozen")
        )
        if is_frozen is want_frozen:
            return True
        if clock() >= deadline:
            return False


def freeze_track(
    client: Any,
    track: int,
    *,
    headless: bool = False,
    osascript: Callable[[str], str] = _osascript,
    click: Callable[[list[Point]], None] = post_clicks,
    sleep: Callable[[float], None] = time.sleep,
    wait_seconds: float = 120.0,
    clock: Callable[[], float] = time.monotonic,
) -> dict[str, Any]:
    """Edit > Freeze Track on the given track; waits until Live reports it frozen."""
    _require_macos()
    _select_track(
        client,
        track,
        _track_names(client),
        headless=headless,
        osascript=osascript,
        click=click,
        sleep=sleep,
    )
    click_menu("Edit", "Freeze Track", osascript)
    if _wait_frozen(
        client,
        track,
        want_frozen=True,
        osascript=osascript,
        sleep=sleep,
        wait_seconds=wait_seconds,
        clock=clock,
    ):
        return {"track": track, "frozen": True}
    return {"track": track, "frozen": False, "note": "Live is still freezing"}


def unfreeze_track(
    client: Any,
    track: int,
    *,
    headless: bool = False,
    osascript: Callable[[str], str] = _osascript,
    click: Callable[[list[Point]], None] = post_clicks,
    sleep: Callable[[float], None] = time.sleep,
    wait_seconds: float = 30.0,
    clock: Callable[[], float] = time.monotonic,
) -> dict[str, Any]:
    """Edit > Unfreeze Track on the given frozen track; waits until unfrozen."""
    _require_macos()
    _select_frozen_track(
        client, track, headless=headless, osascript=osascript, click=click, sleep=sleep
    )
    click_menu("Edit", "Unfreeze Track", osascript)
    if _wait_frozen(
        client,
        track,
        want_frozen=False,
        osascript=osascript,
        sleep=sleep,
        wait_seconds=wait_seconds,
        clock=clock,
    ):
        return {"track": track, "frozen": False}
    return {"track": track, "frozen": True, "note": "Live is still unfreezing"}


def flatten_track(
    client: Any,
    track: int,
    *,
    headless: bool = False,
    osascript: Callable[[str], str] = _osascript,
    click: Callable[[list[Point]], None] = post_clicks,
    sleep: Callable[[float], None] = time.sleep,
    wait_seconds: float = 30.0,
    clock: Callable[[], float] = time.monotonic,
) -> dict[str, Any]:
    """Edit > Flatten on a frozen track; waits until Live reports the track no longer frozen.

    Without Edit > Flatten (Live 12.4), Edit > Bounce Track in Place flattens it instead."""
    _require_macos()
    _select_frozen_track(
        client, track, headless=headless, osascript=osascript, click=click, sleep=sleep
    )
    try:
        flatten_exists = osascript(
            f'tell application "System Events" to exists {_menu_item("Edit", "Flatten")}'
        )
    except OSError as error:
        if not _is_assistive_denied(error):
            raise _ui_failed(error) from error
        # shortcut: the menu is unreadable without the grant; click_menu's fallback reports it
        flatten_exists = "true"
    if flatten_exists.strip() == "false":
        # Live 12.4 replaced Edit > Flatten with Bounce Track in Place, which renders it too.
        return {
            "track": track,
            "flattened": True,
            **_bounce_in_place(osascript, sleep),
            "via": "Bounce Track in Place",
        }
    click_menu("Edit", "Flatten", osascript)
    if _wait_frozen(
        client,
        track,
        want_frozen=False,
        osascript=osascript,
        sleep=sleep,
        wait_seconds=wait_seconds,
        clock=clock,
    ):
        return {"track": track, "flattened": True, **_dialog_after_click(osascript)}
    return {"track": track, "flattened": False, "note": "Live is still flattening"}


def bounce_track(
    client: Any,
    track: int,
    *,
    headless: bool = False,
    osascript: Callable[[str], str] = _osascript,
    click: Callable[[list[Point]], None] = post_clicks,
    sleep: Callable[[float], None] = time.sleep,
) -> dict[str, Any]:
    """Edit > Bounce Track in Place: replaces the track's devices and clips with audio."""
    _require_macos()
    _select_track(
        client,
        track,
        _track_names(client),
        headless=headless,
        osascript=osascript,
        click=click,
        sleep=sleep,
    )
    return {"track": track, "bounced": True, **_bounce_in_place(osascript, sleep)}


def _bounce_in_place(
    osascript: Callable[[str], str], sleep: Callable[[float], None]
) -> dict[str, Any]:
    """Edit > Bounce Track in Place on the selected track; returns the dialog result fields."""
    click_menu("Edit", "Bounce Track in Place", osascript)
    sleep(1.0)
    return _dialog_after_click(osascript)


def clip_to_midi(
    client: Any,
    kind: str,
    track: int,
    clip: int,
    *,
    headless: bool = False,
    osascript: Callable[[str], str] = _osascript,
    click: Callable[[list[Point]], None] = post_clicks,
    sleep: Callable[[float], None] = time.sleep,
) -> dict[str, Any]:
    """Create > Slice/Convert ... to New MIDI Track for an audio clip."""
    _require_macos()
    if kind not in _TO_MIDI:
        raise _fail(
            f"kind must be one of {', '.join(_TO_MIDI)}",
            "Pick a conversion.",
            ErrorCode.INVALID_ARGUMENT,
        )
    names = _track_names(client)
    before = len(names)
    _select_track(
        client,
        track,
        names,
        clip=clip,
        headless=headless,
        osascript=osascript,
        click=click,
        sleep=sleep,
    )
    click_menu("Create", _TO_MIDI[kind], osascript)
    sleep(2.0)
    dialog_fields = _dialog_after_click(osascript)
    after = len(_track_names(client))
    return {
        "kind": kind,
        # Live puts the new MIDI track right after the source track.
        "new_track": track + 1 if after > before else None,
        "track_count": after,
        **dialog_fields,
    }


# Menu items with a word starting like one of these need confirmation: they discard or replace data.
_DESTRUCTIVE_WORDS = re.compile(
    r"\b(bounce|flatten|delete|save|new live set|quit|cut|crop|consolidate|revert)", re.IGNORECASE
)
# Saves the Set to its own file, which 'live-set save' does without confirmation too.
_SAFE_ITEMS = ("save live set",)


def _quoted(label: str, what: str) -> str:
    if any(char in label for char in '"\\\n\r'):
        raise _fail(
            f"{what} must not contain quotes, backslashes or line breaks",
            "Use Live's exact name.",
            ErrorCode.INVALID_ARGUMENT,
        )
    return label


def run_menu_item(
    client: Any,
    menu: str,
    item: str,
    track: int | None = None,
    yes: bool = False,
    *,
    headless: bool = False,
    osascript: Callable[[str], str] = _osascript,
    click: Callable[[list[Point]], None] = post_clicks,
    sleep: Callable[[float], None] = time.sleep,
) -> dict[str, Any]:
    """Click any Live menu item, optionally after selecting a track's header."""
    _require_macos()
    _quoted(menu, "menu")
    _quoted(item, "item")
    if not yes and item.lower() not in _SAFE_ITEMS and _DESTRUCTIVE_WORDS.search(item):
        raise _fail(
            f"{menu} > {item} discards or replaces data and requires --yes",
            "Add --yes to confirm.",
            ErrorCode.INVALID_ARGUMENT,
        )
    if track is not None:
        _select_track(
            client,
            track,
            _track_names(client),
            headless=headless,
            osascript=osascript,
            click=click,
            sleep=sleep,
        )
    click_menu(menu, item, osascript)
    sleep(1.0)
    dialog_fields = _dialog_after_click(osascript)
    return {
        "menu": menu,
        "item": item,
        "track": track,
        **dialog_fields,
    }


def list_menu_items(
    menu: str | None = None, *, osascript: Callable[[str], str] = _osascript
) -> dict[str, Any]:
    """Name and enabled state of every item in Live's menu bar (or one menu). Reads only."""
    _require_macos()
    bars = (
        f'{{menu bar item "{_quoted(menu, "menu")}" of menu bar 1}}'
        if menu
        else "menu bar items of menu bar 1"
    )
    script = f"""
tell application "System Events" to tell process "{PROCESS_NAME}"
  set out to ""
  repeat with mb in ({bars})
    set mn to name of mb
    try
      set ns to name of every menu item of menu 1 of mb
      set es to enabled of every menu item of menu 1 of mb
      repeat with i from 1 to count of ns
        set n to item i of ns
        if n is not missing value then
          set out to out & mn & "|" & n & "|" & (item i of es) & linefeed
        end if
      end repeat
    end try
  end repeat
  return out
end tell
"""
    try:
        text = osascript(script)
    except OSError as error:
        raise _fail("Could not read Live's menus", f"{error}. Is Live running?") from error
    items = []
    for line in text.splitlines():
        menu_name, _, rest = line.partition("|")
        name, _, enabled = rest.rpartition("|")
        if name:
            items.append({"menu": menu_name, "item": name, "enabled": enabled.strip() == "true"})
    if menu and not items:
        raise _fail(
            f"Live has no menu named {menu!r}",
            "Run live-menu list without a menu to see them.",
            ErrorCode.INVALID_ARGUMENT,
        )
    return {"items": items}
