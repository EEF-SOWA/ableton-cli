from __future__ import annotations

import functools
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
    create_app(argv=sys.argv[1:])()
