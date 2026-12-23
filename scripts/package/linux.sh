#!/bin/bash
# phase for Linux as a .deb and as an archive for everybody else.
#   scripts/package/linux.sh <folder with phase and phase-cli> <output folder>
set -euo pipefail
bin=$1 out=$2
root=$(cd "$(dirname "$0")/../.." && pwd)
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$root/Cargo.toml")
case $(uname -m) in x86_64) arch=x64 deb=amd64 ;; aarch64) arch=arm64 deb=arm64 ;; *) echo "no package for $(uname -m)"; exit 1 ;; esac
mkdir -p "$out"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

desktop() { # <what to start>
  cat <<D
[Desktop Entry]
Type=Application
Name=phase
Comment=Say what you want done; phase does it on the screen
Comment[tr]=Ne yapılacağını söyle; phase ekranda yapsın
Exec=$1
Icon=phase
Categories=Utility;Accessibility;
Keywords=voice;agent;automation;mcp;
StartupNotify=false
D
}

# ── the .deb ──
d=$work/deb
install -Dm755 "$bin/phase" "$d/usr/lib/phase/phase"
install -Dm755 "$bin/phase-cli" "$d/usr/lib/phase/phase-cli"
strip "$d/usr/lib/phase/phase" "$d/usr/lib/phase/phase-cli" 2>/dev/null || true
mkdir -p "$d/usr/bin" "$d/usr/share/applications" "$d/usr/share/doc/phase" "$d/DEBIAN"
ln -s ../lib/phase/phase "$d/usr/bin/phase"
ln -s ../lib/phase/phase-cli "$d/usr/bin/phase-cli"
desktop /usr/bin/phase > "$d/usr/share/applications/phase.desktop"
for n in 16 24 32 48 64 128 256 512; do install -Dm644 "$root/brand/icon-$n.png" "$d/usr/share/icons/hicolor/${n}x${n}/apps/phase.png"; done
install -Dm644 "$root/LICENSE" "$d/usr/share/doc/phase/copyright"
cat > "$d/DEBIAN/control" <<D
Package: phase
Version: $version
Architecture: $deb
Maintainer: twayst0 <twayst0@users.noreply.github.com>
Section: utils
Priority: optional
Installed-Size: $(du -sk "$d/usr" | cut -f1)
Depends: libc6, libgtk-3-0t64 | libgtk-3-0, libwebkit2gtk-4.1-0, libgstreamer1.0-0, libgstreamer-plugins-base1.0-0, at-spi2-core, xdg-utils
Recommends: tesseract-ocr, gstreamer1.0-pipewire, xwayland, espeak-ng, curl
Homepage: https://github.com/twayst0/phase
Description: Voice and computer use for the desktop
 Say or type what you want done; phase does it on the screen with a cursor of
 its own while you watch. Works with the Claude, ChatGPT or Google plan you
 already have, and as an MCP server for other programs.
D
dpkg-deb --root-owner-group --build "$d" "$out/phase-linux-$arch.deb" >/dev/null

# ── the archive ──
t=$work/phase
mkdir -p "$t/icons"
cp "$d/usr/lib/phase/phase" "$d/usr/lib/phase/phase-cli" "$root/LICENSE" "$t/"
for n in 32 64 128 256; do cp "$root/brand/icon-$n.png" "$t/icons/"; done
desktop @BIN@ > "$t/phase.desktop"
cat > "$t/install.sh" <<'D'
#!/bin/sh
# Puts phase into your own folders; no root. `./install.sh --remove` takes it out again.
set -e
here=$(cd "$(dirname "$0")" && pwd)
data=${XDG_DATA_HOME:-$HOME/.local/share}
app=$HOME/.local/lib/phase
if [ "${1:-}" = --remove ]; then
  rm -f "$app/phase" "$app/phase-cli" "$app/LICENSE" "$HOME/.local/bin/phase" "$HOME/.local/bin/phase-cli" "$data/applications/phase.desktop"
  for n in 32 64 128 256; do rm -f "$data/icons/hicolor/${n}x${n}/apps/phase.png"; done
  rmdir "$app" 2>/dev/null || true
  echo "phase is removed. Your settings and skills are still in ~/.config/phase, logs in ~/.local/state/phase."
  exit 0
fi
mkdir -p "$app" "$HOME/.local/bin" "$data/applications"
# a running phase keeps the old file until it is started again
for f in phase phase-cli LICENSE; do cp "$here/$f" "$app/.$f.new" && mv "$app/.$f.new" "$app/$f"; done
ln -sf "$app/phase" "$HOME/.local/bin/phase"
ln -sf "$app/phase-cli" "$HOME/.local/bin/phase-cli"
sed "s|@BIN@|\"$app/phase\"|" "$here/phase.desktop" > "$data/applications/phase.desktop"
for n in 32 64 128 256; do mkdir -p "$data/icons/hicolor/${n}x${n}/apps" && cp "$here/icons/icon-$n.png" "$data/icons/hicolor/${n}x${n}/apps/phase.png"; done
missing=$(ldd "$app/phase" | awk '/not found/{print $1}' | tr '\n' ' ')
[ -z "$missing" ] || echo "These libraries are missing: $missing- phase needs GTK 3, WebKitGTK 4.1 and GStreamer from your distribution."
command -v tesseract >/dev/null || echo "Recommended: Tesseract, with which phase reads programs that do not describe themselves."
echo "phase is in $app and in your menu. Start it there, or run: ~/.local/bin/phase"
D
chmod 755 "$t/install.sh"
tar -C "$work" --owner=0 --group=0 -czf "$out/phase-linux-$arch.tar.gz" phase
ls -l "$out"
