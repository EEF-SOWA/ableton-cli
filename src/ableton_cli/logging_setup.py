from __future__ import annotations

import logging
import sys
from pathlib import Path

from .errors import AppError, ErrorCode, ExitCode


def configure_logging(
    verbose: bool, quiet: bool, log_file: str | None, log_level: str = "INFO"
) -> None:
    """Log to stderr at ``log_level`` (--quiet and --verbose win) and all of it to ``log_file``."""
    logger = logging.getLogger("ableton_cli")
    for handler in list(logger.handlers):
        logger.removeHandler(handler)
        handler.close()
    logger.setLevel(logging.DEBUG)
    logger.propagate = False

    if quiet:
        stream_level = logging.ERROR
    elif verbose:
        stream_level = logging.DEBUG
    else:
        stream_level = logging.getLevelNamesMapping()[log_level.strip().upper()]

    stream_handler = logging.StreamHandler(sys.stderr)
    stream_handler.setLevel(stream_level)
    stream_handler.setFormatter(logging.Formatter("%(levelname)s: %(message)s"))
    logger.addHandler(stream_handler)

    if log_file:
        path = Path(log_file)
        try:
            path.parent.mkdir(parents=True, exist_ok=True)
            file_handler = logging.FileHandler(path, encoding="utf-8")
        except OSError as exc:
            raise AppError(
                error_code=ErrorCode.CONFIG_INVALID,
                message=f"Log file could not be opened: {path}",
                hint="Pass a writable file path as --log-file or log_file.",
                exit_code=ExitCode.CONFIG_INVALID,
            ) from exc
        file_handler.setLevel(logging.DEBUG)
        file_handler.setFormatter(
            logging.Formatter("%(asctime)s %(levelname)s [%(name)s] %(message)s")
        )
        logger.addHandler(file_handler)
