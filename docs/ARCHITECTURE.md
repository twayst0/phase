# Architecture

A tour through the code for people who want to change it. Numbers here are measured or read from the code; where a speed depends on the PC, it says so.

- [The layout](#the-layout)
- [One process, one engine](#one-process-one-engine)
- [The way of a sentence](#the-way-of-a-sentence)
- [Seeing](#seeing)
- [Acting](#acting)
- [Agents](#agents)
- [Why it is quick](#why-it-is-quick)
- [Threads](#threads)
- [Safety](#safety)
- [Testing without Windows](#testing-without-windows)

## The layout

```
crates/phase-types    shared types and the traits Backend, Overlay, InputWatch
crates/phase-draw     what every system shares: the cursor and its effects, running words, key names
crates/phase-win      Windows: capture, UI Automation, OCR, input, hooks, windows
crates/phase-linux    the same for Linux: X11, Wayland (compositor or portal), AT-SPI, Tesseract
crates/phase-mac      the same for macOS: ScreenCaptureKit, Accessibility, Vision, event taps
crates/phase-engine   everything that decides: commands, observe/act, safety, MCP, agents, skills
crates/phase-app      phase.exe: the bar's window, tray, keys, local server, speech, command line
ui-src/               the bar's page (Svelte 5 + TypeScript)
ui/index.html         the page after building, one file, embedded into phase.exe
skills/               the built-in skills, embedded as well
brand/                logo and icons
```

`phase-engine` calls no operating system. It speaks to the traits in `phase-types`, so it is tested anywhere with a simulated desktop. Each platform crate is empty on the other systems and offers the same few functions: `init_process`, `backend`, `start_overlay`, `watch`. The numbers and mechanisms below are those of Windows, where phase began.

## One process, one engine

`phase.exe` is the bar, the engine and the MCP server. However many clients are connected, there is one engine and one cursor, and every step shows in the bar.

```
 Claude Desktop, Cursor, VS Code …  ──starts──▶  phase.exe mcp ──┐
                                                                 │ pipe on 127.0.0.1, token
 phase.exe (bar, engine, cursor) ◀───────────────────────────────┘
        │
        └──starts──▶  Claude Code / Codex / Antigravity CLI / Gemini CLI
                               └──starts──▶  phase.exe mcp ──▶ back to the same engine
```

`phase.exe mcp` copies stdin and stdout byte for byte to the running phase. If none runs, it starts one in the background and waits up to six seconds; if that fails, it runs an engine by itself (`mcp --standalone` does this right away).

Files: `phase-app/src/{mcp_cmd,server,state}.rs`, `phase-engine/src/mcp.rs`.

## The way of a sentence

1. **Words arrive.** The recogniser sends the sentence again with every new word.
2. **Early steps** (`lead.rs`). As soon as a part is complete, because the next one has begun, phase does it if it only opens something: an app, a site, a folder, a search, a video. A part must have been heard twice in the same way, since recognisers change their minds. Nothing that sends, types, closes or deletes is done early.
3. **Does phase know it?** (`brain.rs`, `instant.rs`, `quick.rs`, `tube.rs`, `seek.rs`, `english.rs`). First whether it is something to remember: then nothing in it is a command. After that whole sentences are compared with known ones: keys, scrolling, volume, clock, reminders, then apps, folders and sites (Turkish and English), then YouTube, Spotify and Discord. If every part is known, no model is asked.
4. **Otherwise the agent gets it** (`connectors/`), with the list of its parts (`parts.rs`), a picture of the screen (`brief.rs`), fitting skills (`skills.rs`), what the user's notes have about it (`brain.rs`), and the steps of a similar earlier task (`routes.rs`).
5. **The agent calls `act`.** phase carries out the batch and returns the new view. This repeats until the agent calls `done`.
6. **Is it really over?** (`goal.rs`). "Until I say stop" and "until you win" have an end of their own; a `done` that comes too early is not accepted.

What phase did is kept in a journal, with what was in front before and after each step. From that `undo.rs` works out the way back.

## Seeing

`observe.rs` does two things at the same time:

- **The picture** of one monitor, the one the window in front is on (`screens.rs`): DXGI Desktop Duplication, or GDI where that is not available.
- **The elements** of the front window: UI Automation, all properties in one call per window. That is what screen readers use.

Both become a numbered list and a screenshot with the numbers drawn on it.

Some windows tell UI Automation next to nothing: games, drawing programs, pages in browsers that hide their tree. For those phase reads the text with the OCR of Windows (`ocr.rs`, enlarged and in parallel bands) and looks for small, compact shapes that are probably icons (`icons.rs`). Both get numbers, too, so the agent can say "click 71" and need not guess a point.

If nothing has changed since the last view, no picture is sent.

## Acting

An agent aims by number, by visible words, or by a point. `aim.rs`, `track.rs` and `spot.rs` turn that into the right place:

- **By words**: the element with that name, else those words in the picture. A click by words waits up to 2.6 seconds for them, so a batch can name a menu item that only appears after the step before.
- **By point**: a point next to a button lands on the middle of the button.
- **Looked at again**: right before the click phase compares the spot with the picture the agent saw. If it has moved, the click follows. If something else is there now, phase refuses and shows the new view.

Then `exec.rs`: safety check, the cursor glides there, the input is sent, and phase waits until the screen has settled. It compares small fingerprints of the screen instead of sleeping for a fixed time; most clicks settle within 60 to 300 ms.

`repeat.rs` runs a short pattern on its own, many times, until words appear, time is up or nothing changes any more.

**The cursor** is a transparent window that lets everything through and is left out of screenshots. In *Own cursor* mode the real mouse is taken for the moment of the click and put back.

## Agents

`connectors/cli.rs` starts the command-line program of the chosen agent, reads its JSON stream, and shows its steps in the bar. The agent gets phase's MCP server and phase's instructions, and it runs under the plan you are signed in with; API keys in the environment are not passed on to Claude Code and Antigravity, so that nothing is billed by surprise.

For Antigravity, `connectors/session.rs` keeps a process ready that has already read the instructions, and hands the next task to it. It can also begin to think while your last words are still being confirmed; nothing it wants to do is done before the sentence is certain (`intake.rs`).

`clients.rs` is the other direction: it writes phase into the config files of MCP clients, makes a backup first, and touches nothing but its own entry.

## Why it is quick

The model is the slow part: about two seconds before its first word, every turn. So most of the design is about asking it less often.

1. Known sentences never reach it.
2. The first view goes along with the task; there is no "let me look first".
3. `act` takes a whole batch and returns the new view, so a turn is saved with every step that can be foreseen.
4. Clicks by words wait for their target by themselves.
5. A task that took several turns is remembered, and its steps are shown to the agent the next time.
6. `repeat` does a hundred identical steps for the price of one.
7. The process that will do the next task is already running.

## Threads

| Thread | Does |
|---|---|
| main | the bar's window, tray, keys (`tao`, `wry`) |
| engine | a `tokio` runtime: tasks, MCP, the local server, agent processes |
| screen worker | capture requests, input, picture work, one after the other |
| `phase-capture` | Desktop Duplication, bound to its thread |
| `phase-uia` | UI Automation. If an app hangs, the thread is left behind and a new one takes over |
| `phase-ocr` | text recognition, several at once |
| `phase-hooks`, `phase-input-notify` | keyboard and mouse hooks: they set flags and return at once, another thread reacts |
| `phase-overlay` | cursor and marks, one picture per frame of the display |

## Safety

`safety.rs` looks at every action right before it happens and says allow, ask or block. It knows words on buttons (send, delete, pay …, English and Turkish), dangerous command patterns, password fields, banking apps, password managers and wallets. The same action again and again also asks: it may be a loop.

The answer to a card belongs to the exact action it was asked for. *Always this session* is forgotten when phase closes.

`Esc` sets a flag that every step checks, and ends the agent's process with everything it started.

## Testing without Windows

```
cargo test --workspace --exclude phase-win
cargo run -p phase-app --bin phase -- engine --headless --fake
```

The second line runs the engine with a simulated desktop on any system and prints `PHASE_READY` with a port and a token. Open `http://127.0.0.1:<port>/?t=<token>` to see the bar in a browser.

`crates/phase-linux/examples/probe.rs` and the one in `phase-mac` try the real thing: they start a text editor, type, click, read back, move the window and look for the cursor. `scripts/ci/` has the desktops they run on in GitHub's machines. On your own computer they use your screen.

`crates/phase-engine/tests/` has small stand-ins for the agent programs, so whole tasks are played through without a model.
