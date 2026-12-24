from __future__ import annotations

import inspect
from collections.abc import Callable, Container, Generator
from contextlib import nullcontext
from typing import Any

from .command_backend_contract import CommandBackend, CommandError
from .command_backend_validators import _invalid_argument, _non_empty_string

Handler = Callable[[CommandBackend, dict[str, Any]], dict[str, Any]]
DispatchCallable = Callable[[CommandBackend, str, dict[str, Any]], dict[str, Any]]

#: Commands whose backend method is a generator resumed over several Live ticks.
MULTI_TICK_COMMANDS = frozenset({"locator_add", "locator_delete"})
#: Commands that manage undo themselves and must not run inside a batch-wide undo step.
_UNDO_COMMANDS = frozenset({"song_undo", "song_redo", "song_undo_step"})


def _parse_batch_steps(args: dict[str, Any]) -> list[dict[str, Any]]:
    raw_steps = args.get("steps")
    if not isinstance(raw_steps, list):
        raise _invalid_argument(
            message="steps must be an array",
            hint="Pass a JSON array of step objects.",
        )
    if not raw_steps:
        raise _invalid_argument(
            message="steps must not be empty",
            hint="Provide at least one step.",
        )

    steps: list[dict[str, Any]] = []
    for index, item in enumerate(raw_steps):
        steps.append(_parse_batch_step(index=index, item=item))
    return steps


def _parse_batch_step(*, index: int, item: Any) -> dict[str, Any]:
    if not isinstance(item, dict):
        raise _invalid_argument(
            message=f"steps[{index}] must be an object",
            hint="Each step must include name and optional args.",
        )

    name = _non_empty_string("name", item.get("name"))
    if name == "execute_batch":
        raise _invalid_argument(
            message="steps[].name cannot be execute_batch",
            hint="Nested batch execution is not supported.",
        )

    raw_args = item.get("args", {})
    if not isinstance(raw_args, dict):
        raise _invalid_argument(
            message=f"steps[{index}].args must be an object",
            hint="Pass args as a JSON object.",
        )

    return {"name": name, "args": raw_args}


def _batch_step_failed(
    *, index: int, name: str, error: CommandError, results: list[dict[str, Any]]
) -> CommandError:
    return CommandError(
        code="BATCH_STEP_FAILED",
        message=f"Batch step failed at index {index}: {name}",
        hint="Inspect error.details for failed step context.",
        details={
            "failed_step_index": index,
            "failed_step_name": name,
            "failed_error": {
                "code": error.code,
                "message": error.message,
                "hint": error.hint,
                "details": error.details,
            },
            "results": results,
        },
    )


#: Upper bound on generator steps a batch step may run inside one tick.
_FINISH_WITHOUT_TICKS_MAX_STEPS = 1000


def _finish_without_ticks(steps: Generator[None, None, dict[str, Any]]) -> dict[str, Any]:
    # A batch runs inside one tick, so a step waiting for Live (e.g. transport state)
    # cannot hand ticks back; it reports the state as of now instead of blocking.
    for _ in range(_FINISH_WITHOUT_TICKS_MAX_STEPS):
        try:
            next(steps)
        except StopIteration as stop:
            return stop.value
    raise CommandError(
        code="INTERNAL_ERROR",
        message="Batch step generator did not finish within one tick",
        hint="Run the step as its own command instead of inside execute_batch.",
    )


def _require_batchable_steps(steps: list[dict[str, Any]], known_commands: Container[str]) -> None:
    """Reject a batch naming a command that cannot run in it before any step changes Live."""
    for index, step in enumerate(steps):
        name = str(step["name"])
        if name not in known_commands:
            error = _invalid_argument(
                message=f"Unknown command: {name}",
                hint="Use a supported command name.",
            )
        elif name in MULTI_TICK_COMMANDS:
            error = _invalid_argument(
                message=f"{name} spans several Live ticks and cannot run in a batch",
                hint=f"Run '{name}' as its own command.",
            )
        else:
            continue
        raise _batch_step_failed(index=index, name=name, error=error, results=[])


def make_execute_batch_handler(
    dispatch_command: DispatchCallable, known_commands: Container[str]
) -> Handler:
    def _run_steps(backend: CommandBackend, steps: list[dict[str, Any]]) -> list[dict[str, Any]]:
        results: list[dict[str, Any]] = []
        for index, step in enumerate(steps):
            step_name = str(step["name"])
            try:
                step_result = dispatch_command(backend, step_name, dict(step["args"]))
                if inspect.isgenerator(step_result):
                    step_result = _finish_without_ticks(step_result)
            except Exception as exc:
                # Unexpected step errors keep the batch failure shape too.
                step_error = (
                    exc
                    if isinstance(exc, CommandError)
                    else CommandError(
                        code="INTERNAL_ERROR",
                        message=str(exc),
                        hint="Check Ableton Log.txt for details.",
                    )
                )
                raise _batch_step_failed(
                    index=index, name=step_name, error=step_error, results=results
                ) from exc
            results.append({"index": index, "name": step_name, "result": step_result})
        return results

    def _handle_execute_batch(backend: CommandBackend, args: dict[str, Any]) -> dict[str, Any]:
        steps = _parse_batch_steps(args)
        _require_batchable_steps(steps, known_commands)
        undo_step = getattr(backend, "undo_step", nullcontext)
        if any(step["name"] in _UNDO_COMMANDS for step in steps):
            undo_step = nullcontext
        with undo_step():
            results = _run_steps(backend, steps)
        return {
            "step_count": len(steps),
            "stopped_at": None,
            "results": results,
        }

    return _handle_execute_batch
