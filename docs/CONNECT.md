# Connect your agent

*Türkçesi: [CONNECT.tr.md](CONNECT.tr.md)*

phase is an MCP server over stdio. A client that is connected can see your screen and use your mouse and keyboard through phase. Connect only programs you trust with that.

The entry is the same everywhere: the command is the full path of `phase.exe`, the only argument is `mcp`. No key, no address, no token.

Formats checked on **23 December 2026** against the official documentation linked in each section. Clients change; if something here is out of date, please [open an issue](https://github.com/twayst0/phase/issues).

| Client | `phase-cli connect …` | Config file on Windows |
|---|---|---|
| [Claude Code](#claude-code) | `claude-code` | `%USERPROFILE%\.claude.json` |
| [Claude Desktop](#claude-desktop) | `claude-desktop` | `%APPDATA%\Claude\claude_desktop_config.json` ([Store version: elsewhere](#claude-desktop)) |
| [Antigravity](#antigravity-app-ide-and-cli) (app, IDE, CLI) | `antigravity` | `%USERPROFILE%\.gemini\config\mcp_config.json` |
| [Codex](#codex) | `codex` | `%USERPROFILE%\.codex\config.toml` |
| [Cursor / Grok Build](#cursor--grok-build) | `cursor` | `%USERPROFILE%\.cursor\mcp.json` |
| [VS Code / Copilot](#vs-code--github-copilot) | `vscode` | `%APPDATA%\Code\User\mcp.json` and `%USERPROFILE%\.copilot\mcp-config.json` |
| [Gemini CLI](#gemini-cli) | `gemini-cli` | `%USERPROFILE%\.gemini\settings.json` |
| [Windsurf / Devin Desktop](#windsurf--devin-desktop) | by hand | `%APPDATA%\devin\mcp_config.json` |
| [Zed](#zed) | by hand | Zed's `settings.json` |
| [Cline](#cline) | by hand | `cline_mcp_settings.json` |
| [OpenCode](#opencode) | by hand | `%USERPROFILE%\.config\opencode\opencode.json` |

- [The quick way](#the-quick-way)
- [Is it connected?](#is-it-connected)
- [Another client](#another-client)
- [Typical errors](#typical-errors)

## The quick way

```powershell
cd "$env:LOCALAPPDATA\Programs\phase"      # or wherever phase.exe is
.\phase-cli connect                        # lists the clients; a check mark means connected
.\phase-cli connect claude-code            # only shows what would be written
.\phase-cli connect claude-code --write    # writes it
```

`--write`

- makes a copy of the config file first (`….bak-<date and time>`, in the same folder),
- adds or replaces only the entry `phase`; every other server stays as it is,
- does not touch a file it cannot read, but shows the lines to add by hand.

If the file had comments, they are gone afterwards, because it is written anew. They are still in the copy.

The bar can do the same: **Settings → Agent → Other apps (MCP clients)**.

In the examples below, `C:\\Users\\YOU\\AppData\\Local\\Programs\\phase\\phase.exe` stands for your path. In JSON and in normal TOML strings, every backslash is written twice.

## Is it connected?

1. Restart the client, or refresh its MCP servers. Most of them read the config only at the start.
2. Its list of servers shows `phase` with nine tools: `observe`, `act`, `find`, `screenshot`, `windows`, `highlight`, `status`, `recall`, `remember`.
3. Ask it: *Use the phase tool `status`, then `observe`, and tell me which window is in front. Do not click anything.*

If that works, everything works. If phase was not running, it starts by itself; the first call takes a few seconds longer.

Without a client, `phase-cli selftest --real` does the same and only looks.

---

## Claude Code

```powershell
.\phase-cli connect claude-code --write
```

Or with Claude Code's own command:

```powershell
claude mcp add --scope user --transport stdio phase -- "C:\Users\YOU\AppData\Local\Programs\phase\phase.exe" mcp
```

`--scope user` makes it available in all your projects. Without it, the entry counts only for the folder you are in.

In `%USERPROFILE%\.claude.json` it looks like this:

```json
{
  "mcpServers": {
    "phase": {
      "type": "stdio",
      "command": "C:\\Users\\YOU\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"]
    }
  }
}
```

That file holds much more than MCP servers. Change it by hand only while Claude Code is closed.

**Check:** `claude mcp get phase`, or `/mcp` in a session.

**Permission:** Claude Code asks before each new tool. To allow all of phase's tools, add `"mcp__phase__*"` to `permissions.allow` in `%USERPROFILE%\.claude\settings.json`. phase's own confirmation cards still appear.

**Remove:** `claude mcp remove --scope user phase`

**Typical errors**

- *It runs in WSL.* Claude Code in WSL is a Linux program. Give it the path as WSL sees it: `/mnt/c/Users/YOU/AppData/Local/Programs/phase/phase.exe`.
- *Connected in one project only.* It was added without `--scope user`. Remove it there and add it again.
- *A long answer was cut off or saved to a file.* Raise `MAX_MCP_OUTPUT_TOKENS`, or ask for `observe` with `"mode": "text"`.

Source: [code.claude.com/docs/en/mcp](https://code.claude.com/docs/en/mcp)

## Claude Desktop

```powershell
.\phase-cli connect claude-desktop --write
```

By hand: Claude Desktop → **Settings → Developer → Edit Config**, then:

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

Quit Claude Desktop completely, from its icon next to the clock too, and start it again.

**Which file?** There are two places, depending on how Claude Desktop was installed:

| Installed with | File |
|---|---|
| the `.exe` installer | `%APPDATA%\Claude\claude_desktop_config.json` |
| Microsoft Store, WinGet, MSIX | `%LOCALAPPDATA%\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming\Claude\claude_desktop_config.json` |

`phase-cli` writes the first one. If phase does not appear in Claude, look whether the second folder exists, and put the same entry there.

**Check:** the **+** button under the text field → **Connectors**. phase must be in the list.

**Logs:** `mcp.log` and `mcp-server-phase.log`, in `%APPDATA%\Claude\logs` or `%LOCALAPPDATA%\Claude\logs`.

**Remove:** delete the entry `"phase"` from the file, start Claude Desktop again.

**Typical errors**

- *Nothing changes.* The window was closed, but Claude still ran next to the clock. Or it was the wrong one of the two files.
- *The app says the config is not valid.* A comma too many or a single backslash. Paste the file into any JSON checker; there is nothing secret in phase's entry, but there may be in the others.

Sources: [modelcontextprotocol.io](https://modelcontextprotocol.io/docs/develop/connect-local-servers), [about the two folders](https://github.com/anthropics/claude-code/issues/26073)

## Antigravity (app, IDE and CLI)

```powershell
.\phase-cli connect antigravity --write
```

All three read the same file, `%USERPROFILE%\.gemini\config\mcp_config.json`:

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

With the CLI's own command:

```powershell
agy mcp add phase "C:\Users\YOU\AppData\Local\Programs\phase\phase.exe" mcp
```

In the IDE: **…** at the top of the agent panel → **MCP Servers → Manage MCP Servers → View raw config**.

A project can have its own file, `.agents\mcp_config.json`. phase belongs in the global one, since it is about your PC and not about a project.

**Check**

- App: **Settings → Customizations → Installed MCP Servers → Refresh**
- IDE: **Antigravity User Settings → Customizations → Installed MCP Servers → Refresh**
- CLI: start `agy`, type `/mcp`. Or `agy mcp list`.

Antigravity asks the first time a tool is used.

**Remove:** `agy mcp remove phase`, or delete the entry.

**Typical errors**

- *phase does not appear.* Older guides name `%USERPROFILE%\.gemini\antigravity\mcp_config.json`. The current file is the one above.
- *A tool call ends after three minutes.* That is Antigravity's limit. Add `"timeoutSeconds": 600` to the entry if you need more.

If **phase starts Antigravity CLI** (you chose it in the bar), this entry is not needed. phase gives it its tools by itself.

Sources: [antigravity.google/docs/mcp](https://antigravity.google/docs/mcp?tab=ide), [CLI](https://www.antigravity.google/docs/cli/mcp)

## Codex

```powershell
.\phase-cli connect codex --write
```

Or with Codex's own command:

```powershell
codex mcp add phase -- "C:\Users\YOU\AppData\Local\Programs\phase\phase.exe" mcp
```

In `%USERPROFILE%\.codex\config.toml` (or in the folder `CODEX_HOME` names):

```toml
[mcp_servers.phase]
command = "C:\\Users\\YOU\\AppData\\Local\\Programs\\phase\\phase.exe"
args = ["mcp"]
startup_timeout_sec = 30
tool_timeout_sec = 300
```

The two timeouts are worth having: Codex waits 10 seconds for a server to start and 60 for a tool, and phase may have to start its window first or wait for your answer to a confirmation card. `codex mcp add` does not write them; `phase-cli` does.

The CLI, the IDE extension and the ChatGPT desktop app share this file.

**Check:** `codex mcp list`, or `/mcp` in a session.

**Remove:** `codex mcp remove phase`, or delete the block `[mcp_servers.phase]` up to the next `[`.

**Typical errors**

- *"invalid escape sequence"*: single backslashes in a string with `"`. Double them, or use single quotes: `command = 'C:\Users\YOU\…\phase.exe'`.
- *It works in one project only.* A `.codex\config.toml` in the project counts there. phase belongs in the one in your user folder.

Source: [learn.chatgpt.com/docs/extend/mcp](https://learn.chatgpt.com/docs/extend/mcp)

## Cursor / Grok Build

Cursor has been called Grok Build since the end of November 2026. The file has kept its old place.

```powershell
.\phase-cli connect cursor --write
```

`%USERPROFILE%\.cursor\mcp.json`:

```json
{
  "mcpServers": {
    "phase": {
      "type": "stdio",
      "command": "C:\\Users\\YOU\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"]
    }
  }
}
```

The documentation lists `type` as required but leaves it out in its own examples. `phase-cli` leaves it out as well; add it if the server is not accepted.

**Check:** **Customize** in the sidebar shows every server with a switch. The output is under `Ctrl+Shift+U` → **MCP Logs**.

**Remove:** delete the entry `"phase"`.

**Typical errors**

- *It works in the editor but not in a cloud agent.* Cloud agents run on another computer. They can never use your screen.
- *It works in one project only.* It stands in `.cursor\mcp.json` of the project instead of your user folder.

Source: [docs.grok.com](https://docs.grok.com/build/agents-window/mcp) (cursor.com/docs leads there)

## VS Code / GitHub Copilot

VS Code has two kinds of agent sessions, and each has its own file. Choose the one you use, or fill in both.

**Copilot sessions** (the current way) read `%USERPROFILE%\.copilot\mcp-config.json`, as Copilot CLI does. `phase-cli` does not write this file yet, so please add it by hand:

```json
{
  "mcpServers": {
    "phase": {
      "type": "stdio",
      "command": "C:\\Users\\YOU\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"],
      "tools": ["*"]
    }
  }
}
```

Or in VS Code: `Ctrl+Shift+P` → **Chat: Open Customizations → MCP Servers → + → Command (stdio)**, enter the command below, the ID `phase`, then **Global → Copilot Global**.

```
"C:\Users\YOU\AppData\Local\Programs\phase\phase.exe" mcp
```

**Local sessions** (the older way; Microsoft will remove them in February 2027) read `mcp.json` in your profile. This is what `phase-cli connect vscode --write` fills in: `%APPDATA%\Code\User\mcp.json`. Here the outer word is `servers`, not `mcpServers`:

```json
{
  "servers": {
    "phase": {
      "type": "stdio",
      "command": "C:\\Users\\YOU\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"]
    }
  }
}
```

The same in one line, from PowerShell 7:

```powershell
code --add-mcp '{"name":"phase","type":"stdio","command":"C:\\Users\\YOU\\AppData\\Local\\Programs\\phase\\phase.exe","args":["mcp"]}'
```

Windows PowerShell 5.1 drops the inner quotes of such a line. Use `phase-cli` or edit the file there.

**Check:** `Ctrl+Shift+P` → **MCP: List Servers → phase → Show Output**. VS Code asks once whether you trust the server.

**Remove:** **MCP: List Servers → phase**, or delete the entry from the file.

**Typical errors**

- *phase is in the list, but the agent does not use it.* The session is a Copilot session and the entry is only in `mcp.json`. See above.
- *You use VS Code Insiders or VSCodium.* Their folder is `%APPDATA%\Code - Insiders\User` or `%APPDATA%\VSCodium\User`.
- *A window that is connected to WSL, SSH or a container.* The server must run on Windows, so it belongs in your user configuration, not in the one of the remote.

Sources: [configuration reference](https://code.visualstudio.com/docs/agents/reference/mcp-configuration), [managing servers](https://code.visualstudio.com/docs/agents/run/manage-mcp-servers)

## Gemini CLI

Since 18 June 2026, Gemini CLI no longer signs in with personal Google accounts. With a personal account, use [Antigravity CLI](#antigravity-app-ide-and-cli). With an API key or a company licence:

```powershell
.\phase-cli connect gemini-cli --write
```

Or:

```powershell
gemini mcp add --scope user phase "C:\Users\YOU\AppData\Local\Programs\phase\phase.exe" mcp
```

`%USERPROFILE%\.gemini\settings.json`:

```json
{
  "mcpServers": {
    "phase": {
      "command": "C:\\Users\\YOU\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"],
      "timeout": 600000
    }
  }
}
```

`"trust": true` would skip Gemini's questions before each tool. Leave it out until you know what you are doing.

**Check:** `gemini mcp list`, or `/mcp` in a session.

**Remove:** `gemini mcp remove --scope user phase`

**Typical error:** *It works in one folder only.* `gemini mcp add` without `--scope user` writes into the project.

Source: [geminicli.com](https://geminicli.com/docs/tools/mcp-server.md)

## Windsurf / Devin Desktop

Windsurf's documentation now lives with Devin, and the file has moved there, too. `%APPDATA%\devin\mcp_config.json`:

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

The surest way to the right file is through the app: **Open MCP config file** in Cascade's MCP menu, or **Customize → MCPs → This computer**.

**Check:** the same list, after **Refresh**.

**Remove:** delete the entry, refresh.

**Typical error:** *Nothing happens after editing `%USERPROFILE%\.codeium\windsurf\mcp_config.json`.* Older guides name this file. Open the file through the app instead.

Sources: [docs.devin.ai](https://docs.devin.ai/desktop/cascade/mcp.md), [file paths](https://docs.devin.ai/windsurf/plugins/cascade/mcp.md)

## Zed

**Settings → AI → MCP Servers → Add Server → Add Local Server**, or `Ctrl+Shift+P` → **zed: open settings file**:

```json
{
  "context_servers": {
    "phase": {
      "command": "C:\\Users\\YOU\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"],
      "env": {}
    }
  }
}
```

**Check:** a green dot next to `phase` in the same list, with the note "Server is active".

**Permission:** Zed asks before every tool. `agent.tool_permissions` changes that, for one tool with a key like `mcp:phase:observe`.

**Remove:** delete the entry.

**Typical error:** *The server is ignored.* In Zed the outer word is `context_servers`, not `mcpServers`.

Source: [zed.dev/docs/ai/mcp](https://zed.dev/docs/ai/mcp.md)

## Cline

In the Cline panel: the **MCP Servers** icon → **Configure → Configure MCP Servers**. That opens the right file:

- extension in VS Code: `%APPDATA%\Code\User\globalStorage\saoudrizwan.claude-dev\settings\cline_mcp_settings.json`
- CLI: `%USERPROFILE%\.cline\data\settings\cline_mcp_settings.json`

```json
{
  "mcpServers": {
    "phase": {
      "command": "C:\\Users\\YOU\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"],
      "disabled": false,
      "autoApprove": ["observe", "find", "windows", "status"]
    }
  }
}
```

`autoApprove` lists tools that run without a question. These four only look. Better leave `act` out.

**Check:** the same **Configure** tab shows `phase` and its tools.

**Remove:** the bin next to the server, or delete the entry.

**Typical error:** *The tools do not appear after editing.* Switch the server off and on in that list.

Sources: [docs.cline.bot](https://docs.cline.bot/mcp/adding-and-configuring-servers.md), [path in VS Code](https://docs.ionos.com/cloud/ai/mcp-server/connect-to-an-ai-client/cline)

## OpenCode

```powershell
opencode mcp add phase --global -- "C:\Users\YOU\AppData\Local\Programs\phase\phase.exe" mcp
```

In `%USERPROFILE%\.config\opencode\opencode.json` (or `.jsonc`) the current version writes:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "servers": {
      "phase": {
        "type": "local",
        "command": ["C:\\Users\\YOU\\AppData\\Local\\Programs\\phase\\phase.exe", "mcp"]
      }
    }
  }
}
```

Version 1 has no `servers` in between:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "phase": {
      "type": "local",
      "command": ["C:\\Users\\YOU\\AppData\\Local\\Programs\\phase\\phase.exe", "mcp"],
      "enabled": true
    }
  }
}
```

**Check:** `opencode mcp list`

**Remove:** delete the entry.

**Typical error:** *"command" is refused.* OpenCode wants one list with the program and its arguments, not `command` and `args`.

Sources: [current](https://opencode.ai/docs/mcp-servers.md), [version 1](https://opencode.ai/v1/docs/mcp-servers.md)

---

## Another client

Any client that starts local MCP servers will do. It needs:

- **Transport:** stdio
- **Command:** the full path of `phase.exe`. Not `phase-cli.exe`: that one is for people at a terminal
- **Arguments:** `mcp`
- **Timeout for one tool:** at least 60 seconds, better 300
- **Working folder, environment:** nothing special

phase must run on the PC it controls. A client in the cloud, in a container or on another computer cannot use it.

## Typical errors

| What you see | Why, and what to do |
|---|---|
| "spawn … ENOENT", "file not found" | The path is wrong. `Test-Path "C:\…\phase.exe"` must say `True`. Use the full path; `%LOCALAPPDATA%` is not filled in inside most config files. |
| "Unexpected token", "invalid JSON" | A comma after the last entry, a missing comma between two, or single backslashes. |
| The server starts and closes at once | `phase-cli selftest` says what is missing. Then look at the last lines of `%LOCALAPPDATA%\phase\logs\mcp.log`. |
| A timeout at the first call | phase had to start. Try again. If it happens every time, raise the client's start timeout to 30 seconds, or let phase start with Windows. |
| A timeout in the middle | A confirmation card waited for your answer. Look at the screen. |
| The tools are there, but clicks do nothing | The window runs as administrator. See [Troubleshooting](TROUBLESHOOTING.md#it-does-nothing-in-one-certain-window). |
| "The user stopped" | `Esc` was pressed. The agent should ask you before it goes on. |
| It worked until phase was moved | The entry has the old path. Run `phase-cli connect <client> --write` from the new folder. |
| Two clients at once get in each other's way | There is one screen. Let them work one after the other. |

Still stuck? [docs/PROMPTS.md](PROMPTS.md#d-fix-a-connection-that-does-not-work) has a prompt that lets your agent look for the cause itself.
