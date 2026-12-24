#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
REAL_HOME="${HOME}"
ISO_HOME="/tmp/ableton-cli-isolated-home"
CFG_DIR="$ISO_HOME/Library/Application Support/ableton-cli"
mkdir -p "$CFG_DIR"
cat > "$CFG_DIR/config.toml" <<'EOF'
host = "127.0.0.1"
port = 19999
timeout_ms = 150
log_level = "INFO"
protocol_version = 3
EOF
# `example-107`/`example-108` were recorded updating an installed skill.
for agent in .claude .cursor; do
  mkdir -p "$ISO_HOME/$agent/skills/ableton-cli"
  echo placeholder > "$ISO_HOME/$agent/skills/ableton-cli/SKILL.md"
done
if [ "$(uname)" != Darwin ]; then
  mkdir -p "$ISO_HOME/.config/ableton-cli"
  cp "$CFG_DIR/config.toml" "$ISO_HOME/.config/ableton-cli/config.toml"
fi
exec env \
  -u CODEX_HOME \
  -u XDG_CONFIG_HOME \
  HOME="$ISO_HOME" \
  CARGO_HOME="${CARGO_HOME:-$REAL_HOME/.cargo}" \
  RUSTUP_HOME="${RUSTUP_HOME:-$REAL_HOME/.rustup}" \
  ABLETON_CLI_HOST="127.0.0.1" \
  ABLETON_CLI_PORT="19999" \
  ABLETON_CLI_TIMEOUT_MS="150" \
  PATH="$ROOT/rust/isolated-bin:$PATH" \
  "$@"
