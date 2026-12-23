#!/bin/bash
# A picture of the whole screen, with whatever this system has. Usage: scripts/ci/shot.sh <file.png>
if [ "$(uname)" = Darwin ]; then exec screencapture -x "$1"; fi
case "$(uname)" in MINGW* | MSYS*)
  exec powershell -NoProfile -Command "Add-Type -AssemblyName System.Windows.Forms, System.Drawing; \$b = [Windows.Forms.Screen]::PrimaryScreen.Bounds; \$i = New-Object Drawing.Bitmap \$b.Width, \$b.Height; [Drawing.Graphics]::FromImage(\$i).CopyFromScreen(0, 0, 0, 0, \$i.Size); \$i.Save('$(cygpath -w "$1")')" ;;
esac
if [ -n "${WAYLAND_DISPLAY:-}" ]; then exec grim "$1"; fi
exec import -window root "$1"
