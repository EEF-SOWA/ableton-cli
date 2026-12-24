"""Write a whole file at once: readers see the old content or the new, never a part."""

from __future__ import annotations

import os
import shutil
import uuid
from pathlib import Path


def write_atomic(path: Path, payload: bytes) -> None:
    """Write payload to a temporary sibling, flush it to disk, then rename it over path.

    A new file gets the umask's normal permissions; a replaced one keeps its own.
    """
    target = path.resolve()  # replace a symlink's target, not the link
    temporary = target.with_name(f".{uuid.uuid4().hex}.tmp")
    try:
        # Not mkstemp: its files are 0600 whatever the umask says.
        with temporary.open("xb") as handle:
            handle.write(payload)
            handle.flush()
            os.fsync(handle.fileno())
        if target.exists():
            shutil.copymode(target, temporary)
        os.replace(temporary, target)
    except BaseException:
        temporary.unlink(missing_ok=True)
        raise
