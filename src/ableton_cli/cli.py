from __future__ import annotations

import functools
import signal
import sys

from .app_factory import create_app


@functools.cache
def _full_app():  # noqa: ANN202
    return create_app()


def __getattr__(name: str):  # noqa: ANN202
    # `app` is the full CLI (tests, tools); building it imports every command module.
    if name == "app":
        return _full_app()
    raise AttributeError(name)


def main() -> None:
    if sys.platform == "win32":
        # The MCP server stops a timed-out run with Ctrl+Break; make it a KeyboardInterrupt.
        signal.signal(signal.SIGBREAK, signal.default_int_handler)
    create_app(argv=sys.argv[1:])()
