# Changelog

## phase 1.4

- **A second brain.** Say "remember that …", "from now on …", "note this", and phase keeps it in plain Markdown files. Connect your Obsidian vault in Settings → Second brain and it finds what is in your own notes, too; it writes only into a subfolder of its own. All of this works without a language model.
- **One memory for all your agents.** Two new MCP tools: `recall` searches the notes, `remember` adds a line. What you told Claude Code, Codex knows, too. You can switch it off, and keep single notes private: [docs/SECOND-BRAIN.md](docs/SECOND-BRAIN.md).
- **Spotify, YouTube and Discord in English.** "Play Blinding Lights by The Weeknd on Spotify", "play the latest video by Veritasium on YouTube", "message Mia on Discord: I'm late" no longer need an agent. So far this worked in Turkish only.

## phase 1.3

- **Several monitors.** phase works on the monitor the window in front is on, and follows it to another one. An agent can look at each of them (`observe` with `monitor`), click there, drag from one to the other and move a window over; you can say "move the window to the other screen". On Windows, macOS and Linux with X11; in a Wayland session phase still sees one monitor. Tried by automatic tests with a virtual second monitor; two real ones with different scaling were not tried yet.

## phase 1.2

- **Linux and macOS.** The same phase: the bar, speech, its own cursor, the agents and the MCP server. New, and so far tried by automatic tests on real desktops, not by many people. What differs, and what was not tried yet: [docs/INSTALL.md](docs/INSTALL.md#linux).
- **The window that listens stays hidden** on slow PCs, too. When Chrome took more than eight seconds to start, a small window named "phase-stt" could stay on the screen.

## phase 1.1

- **phase no longer opens with Windows by itself.** Switch it on in Settings → General if you want it. If phase 1 has already saved your settings, the switch stays where it was.

## phase 1

The first public version.

- **Say it or type it.** The bar at the bottom of the screen takes a sentence and does it. Steps that only open something begin while you are still speaking.
- **Many things need no model.** Apps and sites, searches, scrolling, tabs, windows, volume and music keys, screenshots, sums, the clock, reminders, undo.
- **Everything else goes to your own agent.** phase starts Antigravity CLI, Claude Code, Codex or Gemini CLI with the subscription you already have. No API key.
- **Works from the outside, too.** `phase.exe mcp` is an MCP server for Claude Code, Claude Desktop, Antigravity, Codex, Cursor / Grok Build, VS Code, Gemini CLI and every other MCP client.
- **Its own cursor.** You see every step. Your mouse and keyboard stay yours; Esc stops everything.
- **Skills.** Short Markdown files that teach phase a job. Built-in ones come with it; yours live in `%APPDATA%\phase\skills`.
- **Long tasks go on until they are done.** `repeat` runs a short pattern locally, `look` shows a part of the screen in full resolution.
- **Answers run along like song lyrics** while the voice reads them. Speech in more than 40 languages, a wake word, a clock, a stopwatch and a countdown on the screen.
- **Careful by default.** Confirmation cards before buttons such as Send, Pay and Delete; password managers and crypto wallets are off limits.
