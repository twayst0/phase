# Install, update, remove

phase runs on Windows 10 and 11, 64-bit, on [Linux](#linux) and on [macOS](#macos).

On Windows it needs no administrator rights and no installer. The window of the bar uses Microsoft's WebView2, which Windows 11 has and Windows 10 almost always has.

- [By hand](#by-hand)
- [With the script](#with-the-script)
- [Check the download](#check-the-download)
- [The first start](#the-first-start)
- [Update](#update)
- [Remove](#remove)
- [Linux](#linux)
- [macOS](#macos)
- [Build it yourself](#build-it-yourself)

## By hand

1. Download `phase-windows-x64.zip` from the [latest release](https://github.com/twayst0/phase/releases/latest).
2. Unpack it into a folder that can stay, for example `%LOCALAPPDATA%\Programs\phase`. MCP clients remember this path, so do not run phase out of the Downloads folder.
3. Start `phase.exe`.

| File | What it is |
|---|---|
| `phase.exe` | everything: the bar, the engine, the MCP server |
| `phase-cli.exe` | the same for terminals: it waits and prints (`phase-cli doctor`) |
| `WebView2Loader.dll` | belongs next to `phase.exe` |

The exe is not signed. If SmartScreen says "Windows protected your PC", choose **More info → Run anyway**, after you have [checked the download](#check-the-download) if you like.

## With the script

[`scripts/install.ps1`](../scripts/install.ps1) does the same and a little more: it checks the SHA256, unpacks to `%LOCALAPPDATA%\Programs\phase`, makes a Start menu shortcut, and asks for each MCP client it finds whether to connect it.

Download it, read it, then run it in PowerShell:

```powershell
irm https://raw.githubusercontent.com/twayst0/phase/main/scripts/install.ps1 -OutFile install.ps1
notepad install.ps1
powershell -ExecutionPolicy Bypass -File install.ps1
```

`-ExecutionPolicy Bypass` counts for this one call only; nothing in Windows is changed.

| Option | |
|---|---|
| `-NoConnect` | do not ask about MCP clients |
| `-Tag phase-1` | a certain release instead of the latest |
| `-Uninstall` | [remove phase](#remove) |

## Check the download

Every release has a file `SHA256SUMS`. In PowerShell, in the folder with both files:

```powershell
(Get-FileHash .\phase-windows-x64.zip).Hash.ToLower()
Select-String 'phase-windows-x64.zip' .\SHA256SUMS
```

Both lines must show the same 64 characters.

That proves the file arrived whole. To prove that it was built by GitHub from this repository, and not by somebody on their own PC, use the [GitHub CLI](https://cli.github.com):

```powershell
gh attestation verify phase-windows-x64.zip --repo twayst0/phase
```

## The first start

1. The bar comes up at the bottom of the screen. Drag it by its logo; it stays where you leave it.
2. Try a few sentences that need no agent: *open notepad*, *scroll down*, *what time is it*.
3. Tap the microphone and talk, or hold `Alt+Shift+Space`, talk, and let go. Windows may ask whether desktop apps may use the microphone.
4. Open **Settings → Agent** and choose the agent you have a plan for. **Install** and **Sign in** open a terminal window; finish there. **Test the connection** tells you which part is missing if something is.
5. Look through **Settings → General** once. phase opens when you sign in to Windows only if you switch that on.

Keys:

| | first choice | when another program has it |
|---|---|---|
| show, hide the bar | `Ctrl+Shift+Space` | `Ctrl+Alt+Space`, then `Ctrl+Alt+P` |
| hold and talk | `Alt+Shift+Space` | `Ctrl+Alt+M`, then `Ctrl+Shift+F9` |
| stop everything | `Esc` | |

The settings show which ones phase got.

If something is not right, ask phase itself:

```powershell
phase-cli doctor          # screen, UI Automation, WebView2, keys, clients
phase-cli selftest        # starts the MCP server on a simulated desktop and talks to it
phase-cli selftest --real # the same on your screen; it only looks
```

## Update

Quit phase from its tray icon, replace the files, start it again. Or run the script again. Your settings, skills and reminders are kept elsewhere and stay.

If "Access is denied" comes up while you replace the files, an MCP client is still using phase: close it, too.

## Remove

With the script:

```powershell
powershell -ExecutionPolicy Bypass -File install.ps1 -Uninstall
```

It removes the files, the shortcut and the entry that starts phase with Windows, and lists what is left.

By hand:

1. Switch off **Settings → General → Open phase when I sign in to Windows**. That removes phase's one entry in the registry (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, value `phase`).
2. Quit phase from its tray icon.
3. Remove `phase` from your MCP clients: [how, for each of them](CONNECT.md).
4. Delete the folder with `phase.exe`.
5. Delete your data, if you do not want to keep it:
   - `%APPDATA%\phase`: settings, skills, reminders, remembered routes
   - `%LOCALAPPDATA%\phase`: logs, browser profiles for speech, the offline speech model

Screenshots you asked for stay in `Pictures\Screenshots`.

## Linux

64-bit Intel/AMD, with GTK 3 and WebKitGTK 4.1 (Ubuntu 22.04, Debian 12, Fedora 38 and newer have them).

**Ubuntu, Debian and relatives:**

```bash
sudo apt install ./phase-linux-x64.deb
```

That also brings what phase likes to have: Tesseract (reads text in programs that do not describe themselves), a voice, the PipeWire part of GStreamer. For Turkish text add `tesseract-ocr-tur`, for other languages the package of theirs.

**Everything else:** unpack `phase-linux-x64.tar.gz` and run `./install.sh`. It copies phase to `~/.local/lib/phase`, makes a menu entry, says which libraries are missing, and needs no root. `./install.sh --remove` takes it out again.

To listen through the browser phase needs Google Chrome or Microsoft Edge as an ordinary package; one from Snap or Flatpak cannot be used, and Chromium has no speech recognition. Without them there is the offline model.

`phase-cli doctor` says what is there and what is missing.

### X11

Everything works: phase sees the screen, windows and elements, has its own cursor, and leaves its bar out of its own pictures. phase switches on the desktop's accessibility service if it is off, because browsers describe their pages only then. Programs that were already open may have to be started again.

### Wayland

Wayland keeps programs apart, so phase has to ask the desktop. What it gets differs:

| | Screen and input | Where windows are | Shortcuts everywhere |
|---|---|---|---|
| **GNOME** | asks you once | not told: phase reads the screen as a picture | from GNOME 48 on |
| **KDE Plasma** | asks you once | yes | yes |
| **Sway** and relatives | directly | yes | set them in the desktop's own configuration |
| **Hyprland** | directly | yes | with its portal |

- phase sees one monitor, also when there are more. (On X11 it works on all of them.)
- The bar and the cursor are X11 windows and need XWayland, which nearly every desktop has.
- `Esc` stops the agent only while the bar is in front. The shortcut *Stop phase* (`Ctrl+Alt+Esc`) works everywhere if the desktop offers shortcuts. If your user may read input devices (group `input`), `Esc` works everywhere, too.
- phase's bar can be seen in its own pictures there; phase paints over it.

If you may choose, log in with an X11 session ("on Xorg"): phase works best there.

**Tested:** by automatic runs on Ubuntu 24.04 with Xfce on X11 and with Sway on Wayland. GNOME, KDE and Hyprland are written after their documentation and were not tried yet.

### Your data on Linux

`~/.config/phase` (settings, skills), `~/.local/state/phase` (logs, browser profiles, the offline model, the permission Wayland gave).

## macOS

macOS 14 or newer, Intel or Apple silicon.

1. Unpack `phase-macos.zip` and move `phase.app` to **Applications**.
2. Open it. phase has no certificate from Apple, so macOS refuses the first time. Go to **System Settings → Privacy & Security**, scroll down, choose **Open Anyway**.
3. macOS asks for two permissions, both under **Privacy & Security**: **Accessibility** (to click and type, and to know what is in a window) and **Screen & System Audio Recording** (to see the screen). Switch phase on in both, then start it again. The microphone is asked for when you talk.

After an update macOS may ask for the permissions again: without a certificate it takes the new version for another program. If a switch is on and phase still says it is missing, remove phase from the list with the minus button and add it again.

For terminals and MCP clients the program is `/Applications/phase.app/Contents/MacOS/phase`:

```bash
/Applications/phase.app/Contents/MacOS/phase-cli doctor
/Applications/phase.app/Contents/MacOS/phase-cli connect claude-code --write
```

The keys are the same as on Windows, with Control and Option. The offline speech model needs `brew install whisper-cpp`.

**Tested:** by automatic runs on Macs with Intel processors. Apple silicon is built the same way and was not tried yet.

### Your data on macOS

`~/Library/Application Support/phase` (settings, skills), `~/Library/Caches/phase` (browser profiles, the offline model), `~/Library/Logs/phase`.

## Build it yourself

See [CONTRIBUTING.md](../CONTRIBUTING.md#build).
