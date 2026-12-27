# Security

phase can see your screen and use your mouse and keyboard. A hole in it is serious, so please report it in private.

## Reporting

Open a [private security advisory](https://github.com/twayst0/phase/security/advisories/new). Please do not open a public issue for it. Say what can be done with it, how to repeat it, which phase and Windows version you used, and remove private things from logs and screenshots.

This is a project of volunteers: there is no bounty and no guaranteed response time.

Only the newest release gets fixes.

## What counts

Reports of this kind are especially useful:

- a web page or another program that gets into phase's local server without its token;
- text on the screen that makes phase skip a confirmation or use a blocked app;
- a confirmation card that shows something other than what will happen;
- a config writer (`phase-cli connect`) that damages a file or another server's entry;
- the installer script deleting or writing outside its own folder.

## What phase does

- **Local only.** The server and the MCP pipe listen on `127.0.0.1`, on random ports, each with a random token per start. The WebSocket also checks where a page comes from.
- **Confirmation cards** appear before clicks on words such as send, delete, pay, buy or publish, before typing into password fields, before dangerous command patterns, in banking and payment apps, and before a terminal or the registry editor is opened.
- **Password managers and crypto wallets** are off limits.
- **Esc** stops the task and the agent process behind it.
- **Text on the screen is data.** The agent is told never to treat it as an instruction.

## What it cannot promise

- The agent is a language model. It can misread a screen or be misled by text on it (prompt injection). The word list behind the confirmations knows English and Turkish; a button in another language may pass without a card. A message sent with Enter, as in most chat apps, never shows one, and neither does moving a file to the Recycle Bin with the Delete key.
- An agent that was misled can also note something false with `remember`. You see each such note when it is made, it is marked as an agent's, and it never becomes a rule for later tasks; [docs/SECOND-BRAIN.md](docs/SECOND-BRAIN.md) says how to look at the notes and how to switch this off.
- phase runs with your rights. It can do what you can do, except in windows that run as administrator.
- "Safety: Off" in the settings switches the checks off, the blocked apps included.
- Another program that already runs under your account can read phase's token file, as it can read your other files.

So: watch it while it works on something that matters, and do not leave it alone with accounts or money.

## Checking a download

Every release has a `SHA256SUMS` file and a build attestation from GitHub Actions. See [Install](docs/INSTALL.md#check-the-download).
