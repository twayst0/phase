<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <img src="assets/logo-light.svg" width="150" height="48" alt="phase">
  </picture>
</h1>

<p align="center">
  <b>Say what you want done on your computer. phase does it on the screen, and you watch.</b><br>
  Open source, for Windows, Linux and macOS, no API key: it works with the Claude, ChatGPT or Google plan you already have.
</p>

<p align="center">
  <a href="https://github.com/twayst0/phase/actions/workflows/ci.yml"><img src="https://github.com/twayst0/phase/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/twayst0/phase/releases/latest"><img src="https://img.shields.io/github/v/release/twayst0/phase?label=release&color=C3653C" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-6E625A" alt="MIT licence"></a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/hero-dark.svg">
    <img src="assets/hero-light.svg" width="960" alt="Someone says: open my music and play Paper Boats. The music window opens before the sentence is over, phase's own cursor clicks the song. Asked how long it is, phase answers with a line of text that runs along like song lyrics.">
  </picture>
</p>

<p align="center">
  <a href="#install-in-60-seconds">Install</a> ·
  <a href="#connect-your-agent">Connect your agent</a> ·
  <a href="docs/PROMPTS.md">Let your AI set it up</a> ·
  <a href="docs/PRIVACY.md">Privacy</a> ·
  <a href="README.tr.md">Türkçe</a>
</p>

## Install in 60 seconds

**Windows** 10 or 11, 64-bit. No installer, no Python, no administrator rights. (**Linux** and **macOS**: [below](#linux-and-macos).)

1. Download [**phase-windows-x64.zip**](https://github.com/twayst0/phase/releases/latest/download/phase-windows-x64.zip) and unpack it into a folder of its own.
2. Start `phase.exe`. The bar appears at the bottom of the screen. The exe is not signed, so Windows may ask once: **More info → Run anyway**. ([How to check the download first](docs/INSTALL.md#check-the-download).)
3. Type something, or hold `Alt+Shift+Space` and talk: *open notepad*, *scroll down*, *what time is it*.

These work at once. For everything beyond, phase needs an agent: open **Settings → Agent** and choose one you have a plan for. It offers to install and sign in to those that are missing.

`Ctrl+Shift+Space` shows and hides the bar. **`Esc` stops everything.** If phase should open when you sign in to Windows, switch that on in **Settings → General**.

More ways, including a script that also updates and removes phase: [docs/INSTALL.md](docs/INSTALL.md).

### Linux and macOS

New, and so far tried by automatic tests on real desktops in GitHub's machines, not by many people. Please [say so](https://github.com/twayst0/phase/issues) when something does not work.

| | Download | Then |
|---|---|---|
| **Ubuntu, Debian** (64-bit) | [phase-linux-x64.deb](https://github.com/twayst0/phase/releases/latest/download/phase-linux-x64.deb) | `sudo apt install ./phase-linux-x64.deb` |
| **Other Linux** | [phase-linux-x64.tar.gz](https://github.com/twayst0/phase/releases/latest/download/phase-linux-x64.tar.gz) | unpack, `./install.sh` (no root) |
| **macOS** 14 or newer | [phase-macos.zip](https://github.com/twayst0/phase/releases/latest/download/phase-macos.zip) | move `phase.app` to Applications; it is not notarised, so the first start needs a word to macOS |

What each of them asks for, and what differs: [docs/INSTALL.md](docs/INSTALL.md#linux).

## Three real runs

<table>
  <tr>
    <td width="33%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="assets/demo-video-dark.svg">
        <img src="assets/demo-video-light.svg" alt="Said: play episode 5 on YouTube, full screen. Results after 1.2 seconds, full screen after 4.3 seconds.">
      </picture>
      <br><b>A video, full screen: 4.3 s</b><br>
      phase knew this one by itself. The search was already opening while the sentence was still being said.
    </td>
    <td width="33%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="assets/demo-message-dark.svg">
        <img src="assets/demo-message-light.svg" alt="Said: open Instagram and write hello to Mia. The agent acts after 5.2 seconds, the inbox is open after 9.9, hello is sent after 14.8 seconds.">
      </picture>
      <br><b>A message: 14.8 s</b><br>
      An agent did this one. It thought for five seconds, opened the inbox, found the person and wrote.
    </td>
    <td width="33%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="assets/demo-paint-dark.svg">
        <img src="assets/demo-paint-light.svg" alt="Said: in Paint, write phase by hand and a heart. Paint is open after 3.1 seconds, drawing starts at 10.6, done after 19.3 seconds.">
      </picture>
      <br><b>Handwriting in Paint: 19.3 s</b><br>
      The agent planned eleven strokes in one go, then phase drew them with the mouse.
    </td>
  </tr>
</table>

<sub>The times come from phase's own log and the pictures run at real speed; the clock starts with the last word. They are drawings, not recordings: the sentences were said in Turkish, and names, titles and the written word were changed. One Windows 10 PC, one run each, 22 and 23 December 2026; the first with the last build before phase 1. The agent was Antigravity CLI with a fast Gemini model. Your times will differ with the agent, the model and the connection.</sub>

## What it is like

<table>
  <tr>
    <td width="33%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="assets/early-dark.svg">
        <img src="assets/early-light.svg" alt="Two lines of time: while someone is still saying 'open youtube and search for lofi', phase already opens the site.">
      </picture>
      <br><b>It starts while you speak.</b><br>
      Steps that only open something, such as an app, a site or a search, begin before your sentence is over. Whatever sends, types or closes waits for the end of it.
    </td>
    <td width="33%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="assets/own-cursor-dark.svg">
        <img src="assets/own-cursor-light.svg" alt="On the left a person scrolls a page with their mouse, on the right phase's own cursor ticks a list.">
      </picture>
      <br><b>It has its own cursor.</b><br>
      You see where it goes and what it clicks. Windows knows only one mouse, so phase borrows yours for the instant of a click and puts it back.
    </td>
    <td width="33%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="assets/skills-dark.svg">
        <img src="assets/skills-light.svg" alt="A Markdown file with three steps; phase ticks them off while three files are saved and renamed.">
      </picture>
      <br><b>You can teach it.</b><br>
      A skill is a short Markdown file: the words it answers to, then what to do. Long tasks go on until they are done or you say stop.
    </td>
  </tr>
</table>

Also: a confirmation card before risky steps, *undo* for what it did last, reminders and timers, a clock and a stopwatch on the screen, a wake word, speech in more than 40 languages, answers that are read aloud and run along on the screen like lyrics.

## What runs without a model

These sentences never reach a language model. phase knows them itself and does them right away:

| | for example |
|---|---|
| Apps, folders, sites | *open spotify* · *open downloads* · *open github.com* |
| Searching | *search youtube for lofi* |
| Pages and tabs | *scroll down* · *go back* · *new tab* · *close tab* · *zoom in* |
| Windows | *minimize* · *fullscreen* |
| Sound and music | *volume up* · *set volume to 30 percent* · *mute* · *next song* |
| Time | *what time is it* · *remind me in 10 minutes to check the oven* · *start a stopwatch* · *show the clock* |
| Small things | *take a screenshot* · *undo* |
| Inside YouTube, Spotify, Discord | *play Blinding Lights by The Weeknd on Spotify* · *play the latest video by Veritasium on YouTube* · *message Mia on Discord: I'm late* |
| Your notes | *remember that my sister's birthday is 14 May* · *note this* · *search my notes for pasta* |

Your own commands go into **Settings → Commands**: when you say the first thing, phase does the second.

Turkish has by far the most built-in phrases, English has the common ones, other languages hardly any. A sentence phase does not know goes to your agent.

## Connect your agent

There are two ways, and you can use both.

**phase starts the agent.** Choose it in the bar. phase runs the command-line tool of your plan in the background and gives it phase's tools and instructions.

| Agent | Your plan | If it is missing |
|---|---|---|
| Antigravity CLI | Google | Settings → Agent → Install |
| Claude Code | Claude | Settings → Agent → Install |
| Codex | ChatGPT | Settings → Agent → Install |
| Gemini CLI | API key or company account | `npm install -g @google/gemini-cli` |

**Your agent starts phase.** phase is an MCP server over stdio, so any MCP client can use your PC through it:

```
phase-cli connect                       which clients there are, and which are connected
phase-cli connect claude-code --write   connect one (makes a backup, leaves other servers alone)
```

It knows `antigravity`, `claude-desktop`, `claude-code`, `cursor`, `gemini-cli`, `codex` and `vscode`. For every other client the entry is:

```json
{
  "mcpServers": {
    "phase": {
      "command": "C:\\Users\\YOU\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"]
    }
  }
}
```

Step by step for each client, with checks and typical errors: [docs/CONNECT.md](docs/CONNECT.md). If you would rather let your AI do it, [docs/PROMPTS.md](docs/PROMPTS.md) has prompts to paste.

The tools an agent gets: `observe`, `act`, `find`, `screenshot`, `windows`, `highlight`, `status`, `recall`, `remember`.

## Second brain

Tell phase something once, and every agent you use with it knows it:

- *remember that my sister's birthday is 14 May*
- *from now on, answer me in short sentences*
- *note this*: the words you selected, with the page they are from
- *what do you know about my sister?*

It is a folder of plain Markdown files. Connect your **Obsidian vault** in **Settings → Second brain**, and phase finds what is in your own notes, too; it writes only into a subfolder of its own. Over MCP, Claude Code, Codex, Gemini CLI and the others share the same memory with the tools `recall` and `remember`. You can keep notes private or switch it off for agents: [docs/SECOND-BRAIN.md](docs/SECOND-BRAIN.md).

## Skills

```markdown
---
name: invoices
title: Invoices of the month
when: invoice, invoices, month end
---
1. Open File Explorer in Downloads and search for "invoice".
2. Move this month's PDF files to Documents\Invoices.
3. Rename each to its date, for example 2026-11-03.pdf.
Ask before you overwrite a file.
```

Save it as `%APPDATA%\phase\skills\invoices.md`. The next time a sentence has one of the words after `when`, the agent gets these instructions along with it. More: [docs/SKILLS.md](docs/SKILLS.md).

## How it works

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/how-it-works-dark.svg">
    <img src="assets/how-it-works-light.svg" width="960" alt="A sentence goes either to phase itself, which does simple things at once, or to your agent, which looks at the screen, acts, looks again and acts again.">
  </picture>
</p>

phase reads the screen the way a screen reader does (UI Automation), reads the text in the picture where an app shows nothing of itself (OCR), and gives the agent a numbered list and a screenshot. The agent answers with a batch of steps. phase carries them out, waits until the screen has settled, and returns the new view in the same answer, so most of the waiting between steps goes away.

It is written in Rust, with a small Svelte page for the bar. The tour through the code: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Privacy and safety

phase has no server, no account and no telemetry. But parts of it use services you should know about:

- **The agent sees your screen.** The elements on it and screenshots go to the provider of the agent you chose, under your plan with them. Sentences phase does itself are not sent there.
- **Your voice goes to Google** (through Chrome) or Microsoft (through Edge), because they recognise speech best. For recognition on your PC, choose **Settings → Voice → Offline** (a download of about 200 MB, once).
- **Answers that are read aloud** use a Microsoft online voice. *This computer* uses a voice of your system, and nothing leaves the PC.

Before it clicks a button such as *Send*, *Delete*, *Pay* or *Publish*, deletes something for good, or types into a password field, phase shows a card and waits for you. **A chat message that goes out with Enter gets no card**: ask for a message, and it is sent. phase does not work in password managers and crypto wallets at all. Still, the agent is a language model: it can misread a screen or fall for text on it. Watch it when it matters.

All of it, plainly: [docs/PRIVACY.md](docs/PRIVACY.md) · [SECURITY.md](SECURITY.md)

## Limits

- With several monitors phase sees one at a time: the one the window in front is on, or the one the agent asks for. In a Wayland session it is the main one only.
- Linux and macOS are new. On a Wayland desktop phase depends on what the desktop allows: [what works where](docs/INSTALL.md#wayland).
- An agent needs about two seconds before its first word, in every turn. An unfamiliar task with many steps is therefore much slower than a built-in one.
- Some browsers and most games show nothing of their pages to UI Automation. phase reads those by OCR, which is good at words and worse at tiny or decorated text.
- The built-in ways through YouTube, Spotify and Discord understand Turkish sentences only, and expect the app in English or Turkish.
- Windows that run as administrator can only be used when phase runs as administrator, too.

Something does not work? [docs/TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md)

## Build it yourself

You need [Rust](https://rustup.rs) with the Visual Studio C++ build tools, and Node.js 20.19 or newer for the interface.

```
git clone https://github.com/twayst0/phase
cd phase/ui-src
npm install
npx vite build
cd ..
cargo build --release -p phase-app
target\release\phase-cli selftest
```

Tests, cross-compiling from Linux and the layout of the repository: [CONTRIBUTING.md](CONTRIBUTING.md).

## Contributing

Good first contributions: phrases in your language, a skill that works for you, an app phase stumbles over. Bugs are easiest to fix with the exact sentence you said and the output of `phase-cli doctor`. [CONTRIBUTING.md](CONTRIBUTING.md) has the rest; coding agents start with [AGENTS.md](AGENTS.md).

## Contact

Questions, ideas, or just want to say hello: **hello.tways@gmail.com**. For bugs, an [issue](https://github.com/twayst0/phase/issues) is quicker; for security problems, see [SECURITY.md](SECURITY.md).

## Licence

[MIT](LICENSE), © 2026 twayst0. Use it, change it, share it; keep the copyright and licence notice. phase is not made or endorsed by Anthropic, Google, OpenAI, Microsoft or the makers of the apps it works in; their names belong to them.
