#!/bin/bash
# Run a command inside a Wayland desktop that nobody sees: Sway on a headless output, with
# XWayland. Usage: scripts/ci/sway.sh <command> …
set -u
export XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-$(mktemp -d)} XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=sway
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman GTK_MODULES=gail:atk-bridge
chmod 700 "$XDG_RUNTIME_DIR"
unset DISPLAY WAYLAND_DISPLAY
conf=$(mktemp); out=$(mktemp); run=$(mktemp)
printf '#!/bin/bash\n%s\necho $? > %q\nswaymsg exit\n' "$(printf '%q ' "$@") > $out.log 2>&1" "$out" > "$run"
chmod +x "$run"
cat > "$conf" <<C
output HEADLESS-1 resolution 1280x800 position 0,0
output HEADLESS-1 bg #d9cfc4 solid_color
default_border normal
for_window [app_id=".*"] floating enable
for_window [class=".*"] floating enable
xwayland force
exec /usr/libexec/at-spi-bus-launcher --launch-immediately
exec sleep 3 && $run
C
timeout "${LIMIT:-240}" dbus-run-session -- sway -c "$conf" >/tmp/sway.log 2>&1
cat "$out.log"
code=$(cat "$out" 2>/dev/null)
[ -n "$code" ] || { echo "sway ended too early:"; tail -20 /tmp/sway.log; code=1; }
exit "$code"
