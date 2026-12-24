"""Live controls the Remote Script cannot reach on Live 12.4 (the Cue Out routing and a
clip's groove chooser), used through their accessibility identifiers (macOS only).

Pressing a chooser opens Live's popup menu, which has no accessibility children, so a
choice is made with the keyboard: Home, Down per item, Return. That brings Live to the
front. The terminal needs Accessibility permission.
"""

from __future__ import annotations

import subprocess
import sys
import time
from collections.abc import Callable
from typing import Any

from .errors import AppError, ErrorCode, ErrorDetailReason, ExitCode
from .live_dialog import PROCESS_NAME, _escape_applescript_string, not_frontmost
from .live_dialog import _osascript as _run_osascript
from .live_menu import _fail, _select_clip
from .live_restart import DEFAULT_APP

CUE_OUT = "SessionView.MainTrack.Mixer.CueOut"
GROOVE_CHOOSER = "ClipDetailView.MainProperties.ClipGrooveView.GrooveChooser"
_KEY_HOME, _KEY_DOWN, _KEY_RETURN = 115, 125, 36
_MAX_ITEMS = 64
_WALK_SECONDS = 180.0
_AX_HINT = (
    "Allow the terminal app under System Settings > Privacy & Security > Accessibility, "
    "and check that Live is running."
)

# Window 1 is Live's main window unless a popup menu is open; the list must be stored in a
# variable first: looping over the expression itself silently matches nothing.
_FIND_SCRIPT = """
tell application "System Events" to tell process "{process}"
  set els to entire contents of window 1
  repeat with r in els
    set e to contents of r
    try
      if (value of attribute "AXIdentifier" of e) is "{identifier}" then
        {action}
      end if
    end try
  end repeat
  return ""
end tell
"""
_READ_ACTION = 'return "=" & ((value of e) as text)'
_PRESS_ACTION = 'perform action "AXPress" of e\n        return "pressed"'
_CLOSE_SETTINGS_SCRIPT = f"""
tell application "System Events" to tell process "{PROCESS_NAME}"
  if not (exists window "Settings") then return "false"
  click (first button of window "Settings" whose subrole is "AXCloseButton")
  return "true"
end tell
"""


def _osascript(script: str) -> str:
    # Walking Live's whole accessibility tree takes seconds, so allow longer than a dialog read.
    return _run_osascript(script, timeout=60)


def gui_fallback_allowed(error: AppError, *, headless: bool) -> bool:
    """Only a Remote Script call Live's API cannot do falls back to Live's window."""
    reason = (error.details or {}).get("reason")
    return (
        not headless
        and sys.platform == "darwin"
        and reason == ErrorDetailReason.NOT_SUPPORTED_BY_LIVE_API.value
    )


def _run(script: str, osascript: Callable[[str], str]) -> str:
    try:
        return osascript(script).strip()
    except (OSError, subprocess.SubprocessError) as error:
        raise _fail(f"Could not use Live's window: {error}", _AX_HINT) from error


def _activate(osascript: Callable[[str], str]) -> None:
    _run(f'tell application "{_escape_applescript_string(DEFAULT_APP)}" to activate', osascript)


def _settings_closed(osascript: Callable[[str], str]) -> bool:
    """Close Live's Settings window if a chooser's Configure... item opened it."""
    return _run(_CLOSE_SETTINGS_SCRIPT, osascript) == "true"


def ax_value(identifier: str, osascript: Callable[[str], str] = _osascript) -> str | None:
    """The value of the element with this AXIdentifier in Live's window 1; None if absent."""
    script = _FIND_SCRIPT.format(process=PROCESS_NAME, identifier=identifier, action=_READ_ACTION)
    out = _run(script, osascript)
    return out[1:] if out.startswith("=") else None


def ax_press(identifier: str, osascript: Callable[[str], str] = _osascript) -> bool:
    """AXPress the element with this AXIdentifier; False if Live's window 1 has none."""
    script = _FIND_SCRIPT.format(process=PROCESS_NAME, identifier=identifier, action=_PRESS_ACTION)
    return _run(script, osascript) == "pressed"


def press_keys(codes: list[int], osascript: Callable[[str], str] = _osascript) -> None:
    # Keys go to whichever app is in front, so check before each one that it is still Live.
    guard = f'  if not (frontmost of process "{PROCESS_NAME}") then return "not_frontmost"'
    lines = "\n".join(f"{guard}\n  key code {code}\n  delay 0.05" for code in codes)
    if _run(f'tell application "System Events"\n{lines}\nend tell', osascript) == "not_frontmost":
        raise not_frontmost()


def _missing(what: str, hint: str) -> AppError:
    return _fail(f"Live's {what} is not on screen", hint)


_CUE_HINT = "Show the Session View mixer's In/Out section (View > In/Out), then try again."
_GROOVE_HINT = "Show the clip in Clip View with its Groove chooser visible, then try again."


def _choose(
    identifier: str,
    steps: int,
    *,
    osascript: Callable[[str], str],
    sleep: Callable[[float], None],
    what: str,
    hint: str,
) -> None:
    """Open the chooser and commit the item `steps` below the first one."""
    if not ax_press(identifier, osascript):
        raise _missing(what, hint)
    sleep(0.3)
    press_keys([_KEY_HOME, *[_KEY_DOWN] * steps, _KEY_RETURN], osascript)
    sleep(0.5)


def _cue_value(client: Any, osascript: Callable[[str], str], sleep: Callable[[float], None]) -> str:
    value = ax_value(CUE_OUT, osascript)
    if value is None:
        # Cue Out shows only in Session View.
        client.view_show("session")
        sleep(0.4)
        value = ax_value(CUE_OUT, osascript)
    if value is None:
        raise _missing("Cue Out chooser", _CUE_HINT)
    return value


def cue_routing_get(
    client: Any,
    *,
    osascript: Callable[[str], str] = _osascript,
    sleep: Callable[[float], None] = time.sleep,
) -> dict[str, Any]:
    # Live lists the choices only in the open popup menu, which has no accessibility
    # children; walking it would change the routing, so the list is left out.
    return {"routing": _cue_value(client, osascript, sleep), "available_routings": None}


def cue_routing_set(
    client: Any,
    routing: str,
    *,
    osascript: Callable[[str], str] = _osascript,
    sleep: Callable[[float], None] = time.sleep,
    clock: Callable[[], float] = time.monotonic,
) -> dict[str, Any]:
    """Step through Cue Out's items until it shows `routing`; restore it if none does."""
    deadline = clock() + _WALK_SECONDS
    original = _cue_value(client, osascript, sleep)
    if original == routing:
        return {"routing": routing, "available_routings": None}
    _activate(osascript)  # the keys go to the frontmost app
    sleep(0.4)

    def choose(steps: int) -> None:
        _choose(
            CUE_OUT, steps, osascript=osascript, sleep=sleep, what="Cue Out chooser", hint=_CUE_HINT
        )

    seen: list[str] = []
    timed_out = False
    try:
        for steps in range(_MAX_ITEMS):
            if clock() >= deadline:
                timed_out = True
                break
            choose(steps)
            if _settings_closed(osascript):
                break  # past the last routing: Live opened Configure... (the Settings window)
            value = _cue_value(client, osascript, sleep)
            if value == routing:
                return {"routing": value, "available_routings": None}
            if seen and value == seen[-1]:
                break  # Down no longer moves: the list ended
            seen.append(value)
        if original in seen:
            choose(seen.index(original))
    except AppError as error:
        # The walk may have left another routing set; name the one to go back to.
        error.details = {**error.details, "original": original, "seen": seen}
        raise
    if timed_out:
        raise AppError(
            error_code=ErrorCode.TIMEOUT,
            message=f"Cue routing {routing!r} was not reached within {_WALK_SECONDS:.0f}s",
            hint=f"Check Cue Out in Live; it was {original!r} before. Then retry.",
            exit_code=ExitCode.TIMEOUT,
            details={"original": original, "seen": seen},
        )
    raise _fail(
        f"Unsupported cue routing: {routing}",
        f"Use one of the exact routing names: {', '.join(seen)}",
        ErrorCode.INVALID_ARGUMENT,
    )


def clear_groove(
    client: Any,
    track: int,
    clip: int,
    *,
    osascript: Callable[[str], str] = _osascript,
    sleep: Callable[[float], None] = time.sleep,
) -> dict[str, Any]:
    """Pick the groove chooser's first item, None, then read the groove back from Live."""
    _select_clip(client, track, clip, sleep)
    _activate(osascript)
    sleep(0.4)
    _choose(
        GROOVE_CHOOSER,
        0,
        osascript=osascript,
        sleep=sleep,
        what="groove chooser",
        hint=_GROOVE_HINT,
    )
    value = ax_value(GROOVE_CHOOSER, osascript)
    if value is None:
        raise _missing("groove chooser", _GROOVE_HINT)
    if value != "None":
        raise _fail(
            f"Live's groove chooser shows {value!r} instead of None",
            "Pick Groove: None in Live's clip view.",
        )
    return client.clip_groove_get(track, clip)
