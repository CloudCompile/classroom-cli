#!/usr/bin/env bash
# Build and install the Rust classroom CLI.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN="${CLASSROOM_BIN:-$HOME/.local/bin}"
CARGO="${CARGO:-$HOME/.cargo/bin/cargo}"
if [ ! -x "$CARGO" ]; then
    CARGO="cargo"
fi

cd "$HERE"
CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" "$CARGO" build --release

mkdir -p "$BIN"
install -m 755 "$HERE/target/release/classroom" "$BIN/classroom"

mkdir -p "$HOME/.config/classroom"
if [ ! -e "$HOME/.config/classroom/config" ]; then
    umask 077
    cat > "$HOME/.config/classroom/config" <<'CFG'
# classroom CLI — chmod 600
# The ONLY Google account the classroom profile may use.
# account=you@yourschool.org
CFG
    chmod 600 "$HOME/.config/classroom/config"
    echo "wrote template $HOME/.config/classroom/config"
fi

echo "installed: $BIN/classroom"
"$BIN/classroom" --help >/dev/null && echo "ok"
