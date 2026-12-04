from __future__ import annotations

import json
from pathlib import Path
from typing import Annotated

import typer

from ...audio_analysis.groove import extract_groove
from ...midi_export import MidiExportError, export_midi
from ...midi_import import MidiImportError, parse_midi_file
from ...runtime import require_writable
from .._params import (
    ClipArgument,
    EndTimeFilterOption,
    NotesFileOption,
    NotesJsonOption,
    PitchFilterOption,
    StartTimeFilterOption,
    TrackArgument,
)
from .._validation import (
    invalid_argument,
    parse_notes_input,
    parse_partial_notes_json,
    parse_pattern_notes,
    require_mutually_exclusive_note_sources,
    require_non_empty_string,
    require_non_negative_float,
    resolve_uri_or_path_target,
)
from ._shared import (
    execute_clip_command,
    notes_without_ids,
    require_float_in_range,
    require_int_in_range,
    resolve_client,
    validate_track_and_clip,
    validated_transform_filters,
)


def register_notes_commands(notes_app: typer.Typer) -> None:
    notes_app.command("add")(clip_notes_add)
    _register_filter_command(notes_app, "get", client_method="get_clip_notes")
    _register_filter_command(notes_app, "clear", client_method="clear_clip_notes")
    notes_app.command("replace")(clip_notes_replace)
    notes_app.command("update")(clip_notes_update)
    notes_app.command("import-browser")(clip_notes_import_browser)
    notes_app.command("import-midi")(clip_notes_import_midi)
    notes_app.command("export-midi")(clip_notes_export_midi)
    groove_app = typer.Typer(help="Clip groove profile commands", no_args_is_help=True)
    groove_app.command("extract")(clip_notes_groove_extract)
    notes_app.add_typer(groove_app, name="groove")
    notes_app.command("quantize")(clip_notes_quantize)
    notes_app.command("humanize")(clip_notes_humanize)
    notes_app.command("velocity-scale")(clip_notes_velocity_scale)
    notes_app.command("transpose")(clip_notes_transpose)


def clip_notes_add(
    ctx: typer.Context,
    track: TrackArgument,
    clip: ClipArgument,
    notes_json: NotesJsonOption = None,
    notes_file: NotesFileOption = None,
    pattern: Annotated[
        str | None,
        typer.Option("--pattern", help="Mini-notation pattern, e.g. 'c3 ~ [e3 g3] c4*2'"),
    ] = None,
    pattern_length: Annotated[
        float,
        typer.Option("--pattern-length", help="Pattern cycle length in beats"),
    ] = 4.0,
    velocity: Annotated[
        int,
        typer.Option("--velocity", help="Default velocity for pattern notes without @velocity"),
    ] = 100,
    gate: Annotated[
        float,
        typer.Option("--gate", help="Sustain fraction of each pattern step, in (0.0, 1.0]"),
    ] = 1.0,
    cycles: Annotated[
        int,
        typer.Option("--cycles", help="Number of cycles to compile across --pattern-length"),
    ] = 1,
    seed: Annotated[
        int | None,
        typer.Option("--seed", help="Random seed for probabilistic '?' steps in --pattern"),
    ] = None,
) -> None:
    def _run() -> dict[str, object]:
        valid_track, valid_clip = validate_track_and_clip(track=track, clip=clip)
        require_mutually_exclusive_note_sources(
            notes_json=notes_json, notes_file=notes_file, pattern=pattern
        )
        if pattern is not None:
            notes = parse_pattern_notes(
                pattern,
                pattern_length=pattern_length,
                velocity=velocity,
                gate=gate,
                cycles=cycles,
                seed=seed,
            )
        else:
            notes = parse_notes_input(notes_json=notes_json, notes_file=notes_file)
        return resolve_client(ctx).add_notes_to_clip(valid_track, valid_clip, notes)

    execute_clip_command(
        ctx,
        command="clip notes add",
        args={"track": track, "clip": clip},
        action=_run,
    )


def _register_filter_command(notes_app: typer.Typer, name: str, *, client_method: str) -> None:
    """Register a notes command that takes only a clip and the note filters."""

    @notes_app.command(name)
    def _command(
        ctx: typer.Context,
        track: TrackArgument,
        clip: ClipArgument,
        start_time: StartTimeFilterOption = None,
        end_time: EndTimeFilterOption = None,
        pitch: PitchFilterOption = None,
    ) -> None:
        def _run() -> dict[str, object]:
            filters = validated_transform_filters(
                track=track,
                clip=clip,
                start_time=start_time,
                end_time=end_time,
                pitch=pitch,
            )
            return getattr(resolve_client(ctx), client_method)(
                track=track,
                clip=clip,
                start_time=filters["start_time"],
                end_time=filters["end_time"],
                pitch=filters["pitch"],
            )

        execute_clip_command(
            ctx,
            command=f"clip notes {name}",
            args={
                "track": track,
                "clip": clip,
                "start_time": start_time,
                "end_time": end_time,
                "pitch": pitch,
            },
            action=_run,
        )


def clip_notes_replace(
    ctx: typer.Context,
    track: TrackArgument,
    clip: ClipArgument,
    notes_json: NotesJsonOption = None,
    notes_file: NotesFileOption = None,
    start_time: StartTimeFilterOption = None,
    end_time: EndTimeFilterOption = None,
    pitch: PitchFilterOption = None,
) -> None:
    def _run() -> dict[str, object]:
        notes = parse_notes_input(notes_json=notes_json, notes_file=notes_file)
        filters = validated_transform_filters(
            track=track,
            clip=clip,
            start_time=start_time,
            end_time=end_time,
            pitch=pitch,
        )
        return resolve_client(ctx).replace_clip_notes(
            track=track,
            clip=clip,
            notes=notes,
            start_time=filters["start_time"],
            end_time=filters["end_time"],
            pitch=filters["pitch"],
        )

    execute_clip_command(
        ctx,
        command="clip notes replace",
        args={
            "track": track,
            "clip": clip,
            "start_time": start_time,
            "end_time": end_time,
            "pitch": pitch,
        },
        action=_run,
    )


def clip_notes_update(
    ctx: typer.Context,
    track: TrackArgument,
    clip: ClipArgument,
    notes_json: Annotated[
        str | None,
        typer.Option(
            "--notes-json",
            help="JSON array of partial note updates, each requiring note_id",
        ),
    ] = None,
    notes_file: Annotated[
        str | None,
        typer.Option("--notes-file", help="Path to JSON file containing partial note updates"),
    ] = None,
) -> None:
    def _run() -> dict[str, object]:
        valid_track, valid_clip = validate_track_and_clip(track=track, clip=clip)
        notes = parse_notes_input(
            notes_json=notes_json,
            notes_file=notes_file,
            parser=parse_partial_notes_json,
        )
        return resolve_client(ctx).update_clip_notes(valid_track, valid_clip, notes)

    execute_clip_command(
        ctx,
        command="clip notes update",
        args={"track": track, "clip": clip},
        action=_run,
    )


def clip_notes_import_browser(
    ctx: typer.Context,
    track: TrackArgument,
    clip: Annotated[int, typer.Argument(help="Destination clip slot index (0-based)")],
    target: Annotated[str, typer.Argument(help="Browser target (URI or path to .alc)")],
    mode: Annotated[
        str,
        typer.Option("--mode", help="Note import mode: replace|append"),
    ] = "replace",
    import_length: Annotated[
        bool,
        typer.Option(
            "--import-length/--no-import-length",
            help="Copy source clip length into the destination clip",
        ),
    ] = False,
    import_groove: Annotated[
        bool,
        typer.Option(
            "--import-groove/--no-import-groove",
            help="Copy source clip groove settings into the destination clip",
        ),
    ] = False,
) -> None:
    def _run() -> dict[str, object]:
        valid_track, valid_clip = validate_track_and_clip(
            track=track,
            clip=clip,
            clip_hint="Use a valid destination clip slot index.",
        )
        valid_mode = require_non_empty_string(
            "mode",
            mode,
            hint="Use --mode replace or append.",
        ).lower()
        if valid_mode not in {"replace", "append"}:
            raise invalid_argument(
                message=f"mode must be one of replace/append, got {mode}",
                hint="Use --mode replace or append.",
            )
        valid_uri, valid_path = resolve_uri_or_path_target(
            target=target,
            hint="Use a browser path or URI for a .alc MIDI clip item.",
        )
        return resolve_client(ctx).load_instrument_or_effect(
            track=valid_track,
            uri=valid_uri,
            path=valid_path,
            target_track_mode="existing",
            clip_slot=valid_clip,
            notes_mode=valid_mode,
            preserve_track_name=False,
            import_length=import_length,
            import_groove=import_groove,
        )

    execute_clip_command(
        ctx,
        command="clip notes import-browser",
        args={
            "track": track,
            "clip": clip,
            "target": target,
            "mode": mode,
            "import_length": import_length,
            "import_groove": import_groove,
        },
        action=_run,
    )


def _run_import_midi(
    ctx: typer.Context, *, track: int, clip: int, file: Path, midi_track: int | None, mode: str
) -> dict[str, object]:
    valid_track, valid_clip = validate_track_and_clip(track=track, clip=clip)
    valid_mode = require_non_empty_string("mode", mode, hint="Use --mode add or replace.").lower()
    if valid_mode not in {"add", "replace"}:
        raise invalid_argument(
            message=f"mode must be one of add/replace, got {mode!r}",
            hint="Use --mode add or replace.",
        )
    if midi_track is not None and midi_track < 0:
        raise invalid_argument(
            message=f"midi_track must be >= 0, got {midi_track}",
            hint="Use a non-negative 0-based --midi-track index.",
        )
    try:
        parsed = parse_midi_file(file, midi_track=midi_track)
    except MidiImportError as exc:
        raise invalid_argument(
            message=str(exc),
            hint="Pass a valid PPQ Standard MIDI File (format 0 or 1).",
        ) from exc
    notes = parsed["notes"]
    client = resolve_client(ctx)
    result = (
        client.replace_clip_notes(
            valid_track, valid_clip, notes, start_time=None, end_time=None, pitch=None
        )
        if valid_mode == "replace"
        else client.add_notes_to_clip(valid_track, valid_clip, notes)
    )
    return {
        **result,
        "imported_count": len(notes),
        "mode": valid_mode,
        "midi_format": parsed["format"],
        "ppq": parsed["ppq"],
        "midi_track": midi_track,
    }


def clip_notes_import_midi(
    ctx: typer.Context,
    track: TrackArgument,
    clip: ClipArgument,
    file: Annotated[
        Path,
        typer.Option("--file", help="Path to a Standard MIDI File (.mid)"),
    ],
    midi_track: Annotated[
        int | None,
        typer.Option("--midi-track", help="0-based SMF track index (default: merge all)"),
    ] = None,
    mode: Annotated[
        str,
        typer.Option("--mode", help="Note import mode: add|replace"),
    ] = "add",
) -> None:
    execute_clip_command(
        ctx,
        command="clip notes import-midi",
        args={
            "track": track,
            "clip": clip,
            "file": str(file),
            "midi_track": midi_track,
            "mode": mode,
        },
        action=lambda: _run_import_midi(
            ctx, track=track, clip=clip, file=file, midi_track=midi_track, mode=mode
        ),
    )


def clip_notes_export_midi(
    ctx: typer.Context,
    track: TrackArgument,
    clip: ClipArgument,
    out: Annotated[
        Path,
        typer.Option("--out", help="Destination Standard MIDI File (.mid)"),
    ],
    bpm: Annotated[
        float | None,
        typer.Option("--bpm", help="Tempo meta event; defaults to the Set tempo"),
    ] = None,
) -> None:
    def _run() -> dict[str, object]:
        require_writable(ctx, "clip notes export-midi")
        valid_track, valid_clip = validate_track_and_clip(track=track, clip=clip)
        client = resolve_client(ctx)
        notes = client.get_clip_notes(
            track=valid_track,
            clip=valid_clip,
            start_time=None,
            end_time=None,
            pitch=None,
        )["notes"]
        tempo = float(bpm) if bpm is not None else float(client.song_info()["tempo"])
        try:
            return export_midi(notes_without_ids(notes), out_path=out, bpm=tempo)
        except MidiExportError as exc:
            raise invalid_argument(
                message=str(exc),
                hint="Export a clip with at least one note and a valid --out path.",
            ) from exc

    execute_clip_command(
        ctx,
        command="clip notes export-midi",
        args={"track": track, "clip": clip, "out": str(out), "bpm": bpm},
        action=_run,
    )


def clip_notes_groove_extract(
    ctx: typer.Context,
    track: TrackArgument,
    clip: ClipArgument,
    grid: Annotated[
        str,
        typer.Option("--grid", help="Groove grid: 1/8, 1/16, 1/8T, or 1/16T"),
    ] = "1/16",
    out: Annotated[
        Path | None,
        typer.Option("--out", help="Write the groove profile JSON to this path"),
    ] = None,
) -> None:
    def _run() -> dict[str, object]:
        valid_track, valid_clip = validate_track_and_clip(track=track, clip=clip)
        notes = resolve_client(ctx).get_clip_notes(
            track=valid_track,
            clip=valid_clip,
            start_time=None,
            end_time=None,
            pitch=None,
        )["notes"]
        if not notes:
            raise invalid_argument(
                message="clip has no notes to extract a groove from",
                hint="Pick a clip that contains MIDI notes.",
            )
        transients = [
            (
                float(note["start_time"]),
                max(0.0, min(1.0, int(note["velocity"]) / 127.0)),
            )
            for note in notes
        ]
        try:
            profile = extract_groove(transients, grid=grid)
        except ValueError as exc:
            raise invalid_argument(
                message=str(exc),
                hint="Use a grid that divides the bar, e.g. --grid 1/16.",
            ) from exc
        if out is not None:
            out.write_text(json.dumps(profile, indent=2) + "\n", encoding="utf-8")
        return {"path": str(out) if out is not None else None, **profile}

    execute_clip_command(
        ctx,
        command="clip notes groove extract",
        args={"track": track, "clip": clip, "grid": grid, "out": str(out) if out else None},
        action=_run,
    )


def clip_notes_quantize(
    ctx: typer.Context,
    track: TrackArgument,
    clip: ClipArgument,
    grid: Annotated[
        str,
        typer.Option("--grid", help="Quantize grid as fraction (for example 1/16) or beats"),
    ] = "1/16",
    strength: Annotated[
        float,
        typer.Option("--strength", help="Quantize strength in [0.0, 1.0]"),
    ] = 1.0,
    start_time: StartTimeFilterOption = None,
    end_time: EndTimeFilterOption = None,
    pitch: PitchFilterOption = None,
) -> None:
    def _run() -> dict[str, object]:
        filters = validated_transform_filters(
            track=track,
            clip=clip,
            start_time=start_time,
            end_time=end_time,
            pitch=pitch,
        )
        valid_grid = require_non_empty_string(
            "grid",
            grid,
            hint="Pass a value like '1/16' or a positive beat value.",
        )
        valid_strength = require_float_in_range(
            name="strength",
            value=strength,
            minimum=0.0,
            maximum=1.0,
            hint="Use --strength in [0.0, 1.0].",
        )
        return resolve_client(ctx).clip_notes_quantize(
            track=track,
            clip=clip,
            grid=valid_grid,
            strength=valid_strength,
            start_time=filters["start_time"],
            end_time=filters["end_time"],
            pitch=filters["pitch"],
        )

    execute_clip_command(
        ctx,
        command="clip notes quantize",
        args={
            "track": track,
            "clip": clip,
            "grid": grid,
            "strength": strength,
            "start_time": start_time,
            "end_time": end_time,
            "pitch": pitch,
        },
        action=_run,
    )


def clip_notes_humanize(
    ctx: typer.Context,
    track: TrackArgument,
    clip: ClipArgument,
    timing: Annotated[
        float,
        typer.Option("--timing", help="Maximum timing shift in beats (>= 0)"),
    ],
    velocity: Annotated[
        int,
        typer.Option("--velocity", help="Maximum velocity shift amount (0-127)"),
    ],
    start_time: StartTimeFilterOption = None,
    end_time: EndTimeFilterOption = None,
    pitch: PitchFilterOption = None,
) -> None:
    def _run() -> dict[str, object]:
        filters = validated_transform_filters(
            track=track,
            clip=clip,
            start_time=start_time,
            end_time=end_time,
            pitch=pitch,
        )
        valid_timing = require_non_negative_float(
            "timing",
            timing,
            hint="Use a non-negative --timing value.",
        )
        valid_velocity = require_int_in_range(
            name="velocity",
            value=velocity,
            minimum=0,
            maximum=127,
            hint="Use --velocity in the 0-127 range.",
        )
        return resolve_client(ctx).clip_notes_humanize(
            track=track,
            clip=clip,
            timing=valid_timing,
            velocity=valid_velocity,
            start_time=filters["start_time"],
            end_time=filters["end_time"],
            pitch=filters["pitch"],
        )

    execute_clip_command(
        ctx,
        command="clip notes humanize",
        args={
            "track": track,
            "clip": clip,
            "timing": timing,
            "velocity": velocity,
            "start_time": start_time,
            "end_time": end_time,
            "pitch": pitch,
        },
        action=_run,
    )


def clip_notes_velocity_scale(
    ctx: typer.Context,
    track: TrackArgument,
    clip: ClipArgument,
    scale: Annotated[
        float,
        typer.Option("--scale", help="Velocity multiplier (>= 0)"),
    ],
    offset: Annotated[
        int,
        typer.Option("--offset", help="Velocity offset (can be negative)"),
    ],
    start_time: StartTimeFilterOption = None,
    end_time: EndTimeFilterOption = None,
    pitch: PitchFilterOption = None,
) -> None:
    def _run() -> dict[str, object]:
        filters = validated_transform_filters(
            track=track,
            clip=clip,
            start_time=start_time,
            end_time=end_time,
            pitch=pitch,
        )
        valid_scale = require_non_negative_float(
            "scale",
            scale,
            hint="Use a non-negative --scale value.",
        )
        return resolve_client(ctx).clip_notes_velocity_scale(
            track=track,
            clip=clip,
            scale=valid_scale,
            offset=offset,
            start_time=filters["start_time"],
            end_time=filters["end_time"],
            pitch=filters["pitch"],
        )

    execute_clip_command(
        ctx,
        command="clip notes velocity-scale",
        args={
            "track": track,
            "clip": clip,
            "scale": scale,
            "offset": offset,
            "start_time": start_time,
            "end_time": end_time,
            "pitch": pitch,
        },
        action=_run,
    )


def clip_notes_transpose(
    ctx: typer.Context,
    track: TrackArgument,
    clip: ClipArgument,
    semitones: Annotated[
        int,
        typer.Option("--semitones", help="Semitone offset (can be negative)"),
    ],
    start_time: StartTimeFilterOption = None,
    end_time: EndTimeFilterOption = None,
    pitch: PitchFilterOption = None,
) -> None:
    def _run() -> dict[str, object]:
        filters = validated_transform_filters(
            track=track,
            clip=clip,
            start_time=start_time,
            end_time=end_time,
            pitch=pitch,
        )
        return resolve_client(ctx).clip_notes_transpose(
            track=track,
            clip=clip,
            semitones=semitones,
            start_time=filters["start_time"],
            end_time=filters["end_time"],
            pitch=filters["pitch"],
        )

    execute_clip_command(
        ctx,
        command="clip notes transpose",
        args={
            "track": track,
            "clip": clip,
            "semitones": semitones,
            "start_time": start_time,
            "end_time": end_time,
            "pitch": pitch,
        },
        action=_run,
    )
