#!/bin/bash
# Run a command inside a small X11 desktop that nobody sees: Xvfb, xfwm4 with its compositor, a
# panel, the accessibility bus. Usage: scripts/ci/x11.sh <command> …
set -u
export DISPLAY=:97 XDG_SESSION_TYPE=x11 XDG_CURRENT_DESKTOP=XFCE GTK_MODULES=gail:atk-bridge NO_AT_BRIDGE=0
unset WAYLAND_DISPLAY
Xvfb $DISPLAY -screen 0 1280x800x24 +extension Composite +extension RANDR >/dev/null 2>&1 &
xvfb=$!
for _ in $(seq 50); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done
dbus-run-session -- bash -c '
  /usr/libexec/at-spi-bus-launcher --launch-immediately >/dev/null 2>&1 &
  xsetroot -solid "#d9cfc4"
  xfwm4 --compositor=on --vblank=off >/tmp/xfwm4.log 2>&1 &
  xfce4-panel >/dev/null 2>&1 &
  sleep 3
  "$@"
  code=$?
  import -window root "${SHOT:-/tmp/x11.png}" 2>/dev/null
  exit $code
' _ "$@"
code=$?
kill $xvfb 2>/dev/null
exit $code
