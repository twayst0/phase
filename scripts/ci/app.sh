#!/bin/bash
# The whole program on a real desktop: the bar comes up, an MCP client gets through to it, a second
# start only shows the first one, and it ends when told to. Usage: scripts/ci/app.sh <folder with phase>
set -u
bin=$1
export PHASE_HOME=$(mktemp -d) PHASE_NO_ASK=1 PHASE_QA=1
log=$PHASE_HOME/local/logs/phase.log
bad=0
say() { if [ "$1" = 0 ]; then echo "✓ $2"; else echo "✗ $2"; bad=$((bad + 1)); fi; }

"$bin/phase" doctor; echo
"$bin/phase" >"$PHASE_HOME/out.txt" 2>&1 &
pid=$!
for _ in $(seq 150); do [ -f "$PHASE_HOME/engine.json" ] && break; sleep 0.2; done
[ -f "$PHASE_HOME/engine.json" ]; say $? "the engine is up"
for _ in $(seq 100); do grep -q "page ready" "$log" 2>/dev/null && break; sleep 0.2; done
grep -q "page ready" "$log"; say $? "the page in the bar's window is ready"
sleep 3
shot=${SHOT:-/tmp/phase-bar.png}; mkdir -p "$(dirname "$shot")"
"$(dirname "$0")/shot.sh" "$shot" && echo "  picture: $shot"
if command -v xwininfo >/dev/null; then
  # all of the bar has to be on the screen, and its window as large as the page wants it
  id=$(xwininfo -root -tree | awk '/"phase": / && !/10x10/ {print $1; exit}')
  geo=$(xwininfo -id "${id:-0}" 2>/dev/null | awk '/Absolute upper-left Y/{y=$NF} /Width:/{w=$NF} /Height:/{h=$NF} /Map State/{m=$NF} END{print w, h, y, m}')
  read -r w h y m <<< "$geo"
  [ "${w:-0}" = 880 ] && [ "$y" -ge 0 ] && [ $((y + h)) -le 800 ] && [ $((y + h)) -ge 700 ] && [ "$m" = IsViewable ]
  say $? "the bar is where it belongs (width, height, top, state: $geo)"
  # … and it has to be painted: its input field is nearly white
  painted() { "$(dirname "$0")/shot.sh" "$shot"; c=$(convert "$shot" -format '%[fx:int(255*p{450,702}.r)] %[fx:int(255*p{450,702}.b)]' info:); read -r r b <<< "$c"; [ "${r:-0}" -gt 232 ] && [ "${b:-0}" -gt 215 ]; }
  ok=1; for _ in $(seq 12); do painted && { ok=0; break; }; sleep 1; done
  say $ok "the bar is painted (its field is $c)"
  if [ $ok != 0 ]; then
    xwininfo -root -tree | head -50; xprop -id "$id" | grep -vE 'ICON|^\s' | head -40
    xwd -silent -id "$id" 2>/dev/null | convert xwd:- /tmp/window-only.png && identify -format '%w x %h, %k colours\n' /tmp/window-only.png
    for v in WEBKIT_DISABLE_DMABUF_RENDERER=1 WEBKIT_DISABLE_COMPOSITING_MODE=1 GDK_SYNCHRONIZE=1; do
      kill -TERM $pid; sleep 2; env "$v" "$bin/phase" >/dev/null 2>&1 & pid=$!; sleep 9
      painted && echo "  with $v: painted ($c)" || echo "  with $v: not painted ($c)"
    done
  fi
fi
"$bin/phase" selftest --real; say $? "an MCP client reaches the running phase"
# what one client notes, another one finds
mcp() { { echo '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"ci","version":"1"}}}'; sleep 1
  echo "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"$1\",\"arguments\":$2}}"; sleep 3; } | "$bin/phase" mcp 2>/dev/null; }
mcp remember '{"text":"The red folder holds the invoices of the garden club"}' | grep -q "Remembered"; say $? "a client can note something"
mcp recall '{"query":"garden club invoices"}' | grep -q "red folder"; say $? "the next client finds it"
find "$PHASE_HOME" -name Memory.md -exec grep -q "red folder" {} \; -print | grep -q .; say $? "it is in a Markdown file"
"$bin/phase" doctor | grep -E 'Capture|Screen'; [ "${PIPESTATUS[0]}" = 0 ]; say $? "a second program can look at the screen, too"
"$bin/phase" & second=$!
for _ in $(seq 100); do kill -0 $second 2>/dev/null || break; sleep 0.2; done
! kill -0 $second 2>/dev/null; say $? "a second start ends at once"
kill -0 $pid 2>/dev/null; say $? "… and the first one lives on"
case "$(uname)" in
  MINGW* | MSYS*) taskkill //PID "$(cat /proc/$pid/winpid)" ;; # asks its window to close
  *) kill -TERM $pid 2>/dev/null ;;
esac
for _ in $(seq 40); do kill -0 $pid 2>/dev/null || break; sleep 0.2; done
! kill -0 $pid 2>/dev/null; say $? "it ends when told to"
kill -9 $pid 2>/dev/null
echo "--- log"; grep -vE "DEBUG" "$log" | cut -d' ' -f2- | cut -c1-220 | head -60
echo "--- printed"; head -20 "$PHASE_HOME/out.txt"
[ $bad = 0 ]
