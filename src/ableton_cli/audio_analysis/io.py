from __future__ import annotations

import wave
from dataclasses import dataclass
from pathlib import Path

from ..errors import AppError, ErrorCode, ExitCode


@dataclass(frozen=True, slots=True)
class AudioData:
    path: Path
    sample_rate: int
    channels: int
    sample_width: int
    frames: bytes

    @property
    def frame_count(self) -> int:
        return len(self.frames) // (self.channels * self.sample_width)

    @property
    def duration_sec(self) -> float:
        return self.frame_count / self.sample_rate


def audio_error(message: str, hint: str) -> AppError:
    return AppError(
        error_code=ErrorCode.INVALID_ARGUMENT,
        message=message,
        hint=hint,
        exit_code=ExitCode.INVALID_ARGUMENT,
    )


def require_existing_audio_path(path: str | Path) -> Path:
    audio_path = Path(path).expanduser()
    if not audio_path.exists():
        raise audio_error(
            message=f"audio file not found: {audio_path}",
            hint="Pass an existing WAV/AIFF/FLAC path.",
        )
    if not audio_path.is_file():
        raise audio_error(
            message=f"audio path is not a file: {audio_path}",
            hint="Pass a render file path.",
        )
    return audio_path


def _unreadable_wav(audio_path: Path) -> AppError:
    return audio_error(
        message=f"unsupported audio format for builtin analysis: {audio_path}",
        hint="Use PCM WAV for deterministic offline analysis.",
    )


def wav_duration_sec(path: str | Path) -> float:
    """Read a PCM WAV file's duration from its header, without decoding its samples."""
    audio_path = require_existing_audio_path(path)
    try:
        with wave.open(str(audio_path), "rb") as wav:
            return wav.getnframes() / wav.getframerate()
    except (wave.Error, EOFError, ZeroDivisionError) as exc:
        raise _unreadable_wav(audio_path) from exc


def read_wav(path: str | Path) -> AudioData:
    audio_path = require_existing_audio_path(path)
    try:
        with wave.open(str(audio_path), "rb") as wav:
            channels = wav.getnchannels()
            sample_width = wav.getsampwidth()
            sample_rate = wav.getframerate()
            frame_count = wav.getnframes()
            raw = wav.readframes(frame_count)
    except (wave.Error, EOFError, ZeroDivisionError) as exc:
        raise _unreadable_wav(audio_path) from exc

    if sample_rate <= 0:
        raise audio_error(message="audio file has no sample rate", hint="Use a valid PCM WAV file.")
    if channels <= 0:
        raise audio_error(message="audio file has no channels", hint="Use a valid PCM WAV file.")
    if sample_width not in {1, 2, 3, 4}:
        raise audio_error(
            message=f"unsupported sample width: {sample_width}",
            hint="Use 8/16/24/32-bit PCM WAV.",
        )

    return AudioData(
        path=audio_path,
        sample_rate=sample_rate,
        channels=channels,
        sample_width=sample_width,
        frames=raw,
    )
