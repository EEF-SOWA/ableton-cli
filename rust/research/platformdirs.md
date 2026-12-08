# Research: `platformdirs` -> Rust Config Directory Resolution

## Primary Sources Checked
- `src/ableton_cli/config.py:38-39`: `Path(user_config_dir("ableton-cli", "ableton-cli")) / "config.toml"`
- `src/ableton_cli/device_profiles.py:28`: `Path(platformdirs.user_config_dir("ableton-cli")) / "device_profiles.json"`
- Installed `platformdirs` (`platformdirs/macos.py`) verified via `uv run python`:
  - `user_config_dir("ableton-cli", "ableton-cli")` -> `~/Library/Application Support/ableton-cli`
  - `user_config_dir("ableton-cli")` -> `~/Library/Application Support/ableton-cli`

## Recommendation
Use a small, zero-or-minimal-dependency helper (or `dirs = "6"`):
- macOS (`target_os = "macos"`): `$HOME/Library/Application Support/ableton-cli` (`dirs::config_dir()` returns `~/Library/Application Support` on macOS, matching `platformdirs` exactly!)
- Linux (`target_os = "linux"`): `$XDG_CONFIG_HOME/ableton-cli` if `XDG_CONFIG_HOME` is non-empty, else `$HOME/.config/ableton-cli`
- Windows (`target_os = "windows"`): `%LOCALAPPDATA%\ableton-cli\ableton-cli` when `appauthor` is passed (`config.toml`), and `%LOCALAPPDATA%\ableton-cli` when omitted (`device_profiles.json`).

## Semantic Traps
- `directories::ProjectDirs::from("", "ableton-cli", "ableton-cli")` on macOS uses `com.ableton-cli.ableton-cli` if qualifier is set or different nesting; **`dirs::config_dir().join("ableton-cli")` matches `platformdirs` byte-for-byte on macOS and Linux**, without extra qualifier directories!
- Respect `$HOME` changes in tests (never cache `HOME` in a `OnceLock` across calls if tests override env).
