# When something does not work

Start with these two. They name most problems by themselves:

```powershell
phase-cli doctor
phase-cli selftest
```

If `phase-cli` is not found, use its full path: `& "$env:LOCALAPPDATA\Programs\phase\phase-cli.exe" doctor`.

The logs are in `%LOCALAPPDATA%\phase\logs`: `phase.log` for the app, `mcp.log` for clients that connect from outside. They contain what you said and window titles, so read them before you show them to anybody.

- [Starting](#starting)
- [Speech](#speech)
- [Agents](#agents)
- [Clicking and seeing](#clicking-and-seeing)
- [Keys](#keys)
- [Still stuck](#still-stuck)

## Starting

### "Windows protected your PC"

The exe is not signed; a certificate costs money every year. SmartScreen shows this for every program it does not know yet. **More info → Run anyway.** If you want to be sure first, [check the download](INSTALL.md#check-the-download).

If there is no *Run anyway*, an administrator has forbidden unknown programs, or Smart App Control is on (Windows 11, Windows Security → App & browser control). phase cannot get around that and does not try to.

### The antivirus removes or blocks it

phase takes pictures of the screen, watches the keyboard for `Esc` and moves the mouse. Some malware does the same, so a scanner may be suspicious of an unknown, unsigned program.

1. Check that the file is the one from the release: [checksum and attestation](INSTALL.md#check-the-download). If it is not, delete it and please report it.
2. If it is, allow this one file. Do not switch the scanner off, and do not exclude whole folders.
3. Report it to the maker of the scanner as a false alarm. That helps the next person.

### Nothing appears

- Press `Ctrl+Shift+Space`; the bar may be hidden. Look for phase's icon next to the clock, too.
- `phase-cli doctor` shows whether **WebView2** is there. If not, install the [Evergreen runtime](https://go.microsoft.com/fwlink/p/?LinkId=2124703) from Microsoft.
- `WebView2Loader.dll` belongs in the same folder as `phase.exe`. Do not start phase from inside the zip.

### Files cannot be replaced while updating

phase, or a client that started it, is still running. Quit phase from the tray, close the MCP client, try again.

## Speech

### The microphone does nothing

Windows Settings → Privacy & security → Microphone: switch on **Microphone access** and **Let desktop apps access your microphone**. Then choose the right microphone under System → Sound → Input.

### It listens but writes nothing, or stops at once

Recognition runs in an invisible Chrome or Edge window and needs the internet.

- Neither of the two is installed, or a company policy forbids speech recognition: choose Settings → Voice → Speech recognition → **Offline**.
- A VPN or a firewall blocks Google's or Microsoft's speech service: the same.

### It understands the wrong words

Check the language in Settings → Voice. Names of apps and people are hardest; a sentence that says what the thing is ("the app Figma") helps. If the same word goes wrong again and again, make a command of your own for it in Settings → Commands.

### No voice, or the voice of a robot

The natural voice comes from Edge and needs the internet. Without it phase takes a voice of Windows. More voices: Windows Settings → Time & language → Speech → Add voices.

## Agents

### "The agent CLI is not installed" though it is

phase looks in `PATH` and in the usual places. A program that was installed while phase was running shows up after phase is started again. You can also name it: set the environment variable `PHASE_CLAUDE_PATH`, `PHASE_CODEX_PATH`, `PHASE_AGY_PATH` or `PHASE_GEMINI_PATH` to the full path of the program.

### "Sign in first"

Open a terminal, run the agent once (`claude`, `codex login`, `agy login`), sign in, come back. Settings → Agent → **Test the connection** shows which step is missing.

### Gemini CLI no longer signs in

Google ended the sign-in with personal accounts in Gemini CLI on 18 June 2026. With a personal account, use Antigravity CLI; it is the same Google plan. Gemini CLI still works with an API key or a company licence.

### The client does not show phase

[CONNECT.md](CONNECT.md) has the steps and typical errors for each client. The most common reasons: the client was not restarted, the path in the config is wrong, or the JSON has a comma too many.

### It is slow

The first word of a model takes about two seconds, in every turn. What helps: say everything in one sentence, choose a fast model (Settings → Agent → Model), and write a [skill](SKILLS.md) for things you do often.

## Clicking and seeing

### It does nothing in one certain window

If that program runs **as administrator**, Windows does not let a normal program send it clicks or keys. Close phase and start it as administrator (right-click → Run as administrator). Do that only while you need it: the agent then has those rights, too.

Password managers and crypto wallets are blocked on purpose.

### Several monitors

phase works on the monitor the window in front is on and follows it when that changes. An agent can look at another one (`observe` with `"monitor": 2`; 1 is the main one), click there, drag something across and move a window over. "Move the window to the other screen" works without an agent, too.

If it looks at the wrong one, click the window you mean, then say what you want. In a Wayland session phase sees the main monitor only.

### It clicks beside the target

- Tell us which app it was. With `phase-cli doctor` output and the size and scaling of your screen it can usually be fixed.
- Games in exclusive full screen: switch to *borderless* or *windowed*.
- Very small text: zoom in on the page (`Ctrl` and `+`).

### It asks too often, or not at all

Settings → General → Safety. *Strict* asks more. *Balanced* asks before things that cannot be taken back. *Off* switches off every check, the blocked apps included; better leave it alone.

### The bar is not in my screenshots

phase hides it from screenshots while it works, so that the agent does not see it. Settings → Appearance → Hide phase from screenshots.

## Keys

`Ctrl+Shift+Space` or `Alt+Shift+Space` does nothing: another program has the key. phase then takes the next free one and shows it in the settings. To get the first one back, free it in the other program and start phase again.

`Alt+Shift` also switches the keyboard layout in Windows if you have more than one. If that bothers you: Windows Settings → Time & language → Typing → Advanced keyboard settings → Input language hot keys.

## Still stuck

[Open an issue](https://github.com/twayst0/phase/issues/new?template=bug.yml) with the exact sentence you said, what happened, your Windows version and the output of `phase-cli doctor`. Take out names, messages and paths that are nobody's business.
