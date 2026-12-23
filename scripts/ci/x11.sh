#!/bin/bash
# Run a command inside a small X11 desktop that nobody sees: Xvfb, xfwm4 with its compositor, a
# panel, the accessibility bus. Usage: scripts/ci/x11.sh <command> …
# TWO=1: with a second monitor on the left of the main one.
set -u
export DISPLAY=:97 XDG_SESSION_TYPE=x11 XDG_CURRENT_DESKTOP=XFCE GTK_MODULES=gail:atk-bridge NO_AT_BRIDGE=0
unset WAYLAND_DISPLAY
size=1280x800x24
[ -n "${TWO:-}" ] && size=2560x800x24
# (-noreset: the monitors would be gone with the first program that ends)
Xvfb $DISPLAY -noreset -screen 0 $size +extension Composite +extension RANDR >/dev/null 2>&1 &
xvfb=$!
for _ in $(seq 50); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done
if [ -n "${TWO:-}" ]; then
  # the whole picture belongs to an output called "screen": the monitor that takes it over goes first
  xrandr --setmonitor side 1280/338x800/211+0+0 none
  xrandr --setmonitor '*main' 1280/338x800/211+1280+0 screen
  xrandr --listmonitors
fi
dbus-run-session -- bash -c '
  /usr/libexec/at-spi-bus-launcher --launch-immediately >/dev/null 2>&1 &
  xsetroot -solid "#d9cfc4"
  xfwm4 --compositor=on --vblank=off >/tmp/xfwm4.log 2>&1 &
  xfce4-panel >/dev/null 2>&1 &
  sleep 3
  "$@"
  code=$?
  import -window root /tmp/x11-afterwards.png 2>/dev/null
  exit $code
' _ "$@"
code=$?
kill $xvfb 2>/dev/null
exit $code
