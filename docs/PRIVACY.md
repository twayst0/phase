# Privacy

phase sees your screen, hears you when you talk to it, and uses your mouse and keyboard. This page says what leaves your PC, to whom, and what stays.

The short version:

| What | Goes to | When | How to avoid it |
|---|---|---|---|
| Screen contents and your task | the provider of your agent (Google, Anthropic, OpenAI …) | when an agent works | use only sentences phase does itself |
| Your voice | Google (Chrome) or Microsoft (Edge) | while phase listens | Settings → Voice → Offline |
| The text of answers | Microsoft | when they are read with the natural voice | Settings → Voice → This computer, or off |
| Usage data, crash reports | nobody | never | |

phase has no server, no account, no telemetry and no update check. (The parts it borrows, Chrome or Edge for speech and WebView2 for the bar, are programs of Google and Microsoft and follow their own rules.)

## The agent sees your screen

When a task goes to an agent, phase gives it:

- your sentence and, for a follow-up, what the last task did;
- the title of the window in front, the titles of the open windows, the elements in the front window with their names and values, and the text read from the picture;
- screenshots of the monitor phase works on (with several: the one the window in front is on, or another one the agent asks for);
- the names of apps in your Start menu, up to 90, so that it finds the one you mean;
- the skills that fit the task, and the steps of a similar earlier task;
- from your [second brain](SECOND-BRAIN.md): what you said should hold for every task, and at most a few short passages of your notes that fit this one. If you connected an Obsidian vault or another folder, they can come from any note in it. Off: Settings → Second brain → *Agents may use my notes*.

All of this goes through the agent's own program (Antigravity CLI, Claude Code, Codex, Gemini CLI) to its provider. What the provider keeps, and whether it learns from it, depends on your plan and your settings there. phase cannot change that.

The same is true for an MCP client that uses phase from outside: what `observe`, `act`, `find`, `windows`, `screenshot` and `recall` return goes to the model of that client.

So close what nobody should see before you give an agent a task. phase does not black out parts of the picture. It never reads what stands in a password field, and it asks before typing into one.

Sentences that phase does itself are not sent to an agent.

**What the agent's program keeps on your PC.** phase starts Claude Code and Codex without saving the session. Antigravity saves every conversation with its screenshots; phase deletes the ones it opened itself after 3 days (Settings → Clean-up: 1, 3, 7, 30 days or never). Conversations you opened yourself are not touched.

## Your voice

phase listens when you tap the microphone, hold the key, or have the wake word switched on.

- **Default.** phase opens an invisible Chrome window with a profile of its own and uses the speech recognition built into the browser. The audio goes to Google. Without Chrome it takes Edge, and the audio goes to Microsoft. phase itself stores no audio.
- **Offline.** Settings → Voice → Speech recognition → Offline uses [whisper.cpp](https://github.com/ggml-org/whisper.cpp) on your PC. The first time, phase downloads about 200 MB from GitHub and Hugging Face and checks their SHA256. After that, no audio leaves the PC.
- **Hands-free listening** switches itself off after two minutes without speech.
- **The wake word** is off until you switch it on. It needs the browser's recognition: while it is on, the microphone stays open and what is said near it goes to Google. If you do not want that, leave it off and use the key.

## Answers that are read aloud

The *natural voice* is an online voice of Microsoft Edge: the text of the answer goes to Microsoft to be spoken. *This computer* uses a voice of your system; nothing leaves the PC. Both can be switched off.

## What stays on your PC

| Where | What |
|---|---|
| `%APPDATA%\phase\prefs.json` | settings, your own commands |
| `%APPDATA%\phase\skills\` | your skills |
| `%APPDATA%\phase\brain\`, or `phase` in the folder you chose | what you told phase to remember, your notes |
| `%APPDATA%\phase\routes.json` | steps of earlier tasks, at most 60, so that they go faster next time |
| `%APPDATA%\phase\timers.json` | reminders and timers |
| `%APPDATA%\phase\engine.json`, `engine.token` | how `phase.exe mcp` finds the running phase; new at every start |
| `%LOCALAPPDATA%\phase\logs\` | logs, at most 3 MB each |
| `%LOCALAPPDATA%\phase\webview\`, `stt-browser\`, `tts-browser\` | browser profiles of the bar and of speech |
| `%LOCALAPPDATA%\phase\voice\` | the offline speech model, if you downloaded it |
| `Pictures\Screenshots\` | screenshots you asked for |

On Linux `%APPDATA%\phase` is `~/.config/phase` and `%LOCALAPPDATA%\phase` is `~/.local/state/phase`; on macOS they are `~/Library/Application Support/phase` and `~/Library/Caches/phase`, with the logs in `~/Library/Logs/phase`. On a Wayland desktop there is one file more, `portal-token`: with it the desktop knows phase again and does not ask each time whether it may see the screen.

**The logs contain what you said**, window titles, and names of elements phase clicked. They never leave your PC by themselves. Read them before you attach them to an issue.

To forget everything, quit phase and delete both `phase` folders.

## Your notes

phase reads the Markdown files in its own folder or in the one you chose, keeps an index of them in memory only, and searches them on your PC. It never reads notes tagged `#private` or with `phase: no` at the top, folders called `private` and hidden folders, and leaves out lines that look like a password, a key or a card number. That goes by the looks of a line and can miss one, so keep secrets elsewhere.

To list your vaults in the settings, phase reads Obsidian's own list of them (`obsidian.json`), when you open that page. *Note this* copies what is selected by way of the clipboard and puts back the text that was on it. Of a page's address it keeps what stands before the `?`, except for YouTube videos and Hacker News posts.

## The local server

The bar is a web page that phase shows to itself. For that it listens on `127.0.0.1`, on a random port, and so does the pipe for `phase.exe mcp`. Both want a random token that is new at every start, and the page connection also checks its origin. Other computers cannot reach them. Another program that runs under your account could read the token from its file, as it could read your other files.

## Keyboard and mouse

phase watches the keyboard and the mouse while it runs, for three things: `Esc` stops it; if you switch *Own cursor* off, your own input pauses it; and it counts key presses, without looking at which keys, so that *undo* does not undo something you typed. Keys are not recorded. (Linux: through the X server, or from the input devices if your user may read them. macOS: through an event tap, which is what the Accessibility permission is for.)

## Questions

Something here is wrong or missing? That is a bug: [open an issue](https://github.com/twayst0/phase/issues). For a security problem, see [SECURITY.md](../SECURITY.md).
