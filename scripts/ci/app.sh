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
shot=${SHOT:-/tmp/phase-bar.png}
"$(dirname "$0")/shot.sh" "$shot" && echo "  picture: $shot"
if command -v xwininfo >/dev/null; then
  # all of the bar has to be on the screen, and its window as large as the page wants it
  geo=$(xwininfo -name phase | awk '/Absolute upper-left Y/{y=$NF} /Width:/{w=$NF} /Height:/{h=$NF} END{print w, h, y}')
  read -r w h y <<< "$geo"
  [ "${w:-0}" = 880 ] && [ "$y" -ge 0 ] && [ $((y + h)) -le 800 ] && [ $((y + h)) -ge 700 ]
  say $? "the bar is where it belongs (width, height, top: $geo)"
  xwininfo -root -tree | grep -E '"phase|chrome' | grep -v overlay | head
fi
"$bin/phase" selftest --real; say $? "an MCP client reaches the running phase"
"$bin/phase" & second=$!
for _ in $(seq 100); do kill -0 $second 2>/dev/null || break; sleep 0.2; done
! kill -0 $second 2>/dev/null; say $? "a second start ends at once"
kill -0 $pid 2>/dev/null; say $? "… and the first one lives on"
kill -TERM $pid 2>/dev/null
for _ in $(seq 40); do kill -0 $pid 2>/dev/null || break; sleep 0.2; done
! kill -0 $pid 2>/dev/null; say $? "it ends when told to"
kill -9 $pid 2>/dev/null
echo "--- log"; grep -vE "DEBUG" "$log" | cut -d' ' -f2- | cut -c1-220 | head -60
echo "--- printed"; head -20 "$PHASE_HOME/out.txt"
[ $bad = 0 ]
