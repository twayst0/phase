#!/bin/bash
# A picture of the whole screen, with whatever this system has. Usage: scripts/ci/shot.sh <file.png>
if [ "$(uname)" = Darwin ]; then exec screencapture -x "$1"; fi
if [ -n "${WAYLAND_DISPLAY:-}" ]; then exec grim "$1"; fi
exec import -window root "$1"
