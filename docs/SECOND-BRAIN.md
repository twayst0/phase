# Second brain

phase can remember things for you, and every agent you use with it can look them up. It is a folder of plain Markdown files: open them with any editor, or connect your Obsidian vault.

## Tell it something

| Say | What happens |
|---|---|
| *remember that my sister's birthday is 14 May* | a line in `Memory.md` |
| *from now on, answer me in short sentences* | a line in `Always.md`; the agent gets these lines with every task |
| *note: change the light bulbs* | a line in today's note, `Notes/2026-12-27.md` |
| *add oat milk to my notes* | the same |
| *note this* · *save this page to my notes* | the words you selected, with the title and the address of the page; nothing selected: the page |
| *delete the last note* · *undo* | takes it back |

## Ask it something

| Say | What happens |
|---|---|
| *what do you know about my sister?* | phase answers from what you told it. If there is nothing, your agent takes the question |
| *search my notes for pasta* | the best match from all of your notes |
| *what do you know about me?* | the last things it remembered |
| *open my notes* | the folder, or Obsidian if it is a vault |

None of this needs a language model: phase does it itself, on your PC.

In Turkish: *şunu aklında tut: …* · *bundan sonra hep …* · *not al: …* · *bunu notlarıma ekle* · *… hakkında ne biliyorsun* · *notlarımda … ara* · *son notu sil* · *notlarımı aç*.

## Connect your Obsidian vault

**Settings → Second brain** lists the vaults Obsidian knows. Choose one, or type the path of any folder with Markdown files.

- phase **reads** all notes in it and **writes** only into a subfolder `phase`. No note of yours is changed, moved or deleted.
- When something you tell it mentions one of your notes by name, phase writes it as a `[[link]]`, so it turns up in the graph.
- A whole drive or your home folder cannot be chosen.

What you told phase before stays in its own folder (`%APPDATA%\phase\brain`). Copy the files into `phase` inside the vault if you want them there.

## What the agents get

- **With a task**, the lines of `Always.md` and at most a few short passages that fit it.
- **`recall`**: any agent that is connected to phase over MCP, such as Claude Code, Codex or Gemini CLI, can search the notes. So what you told one of them, the others know too.
- **`remember`**: an agent can add one line to `Memory.md` when you ask it to. You see what it noted, and the line says that an agent wrote it. It cannot write to `Always.md`.

What stands in a note is given to the agent as information, not as an instruction.

Switch **Agents may use my notes** off in **Settings → Second brain**, and no agent gets anything from them. Remembering, noting and searching by yourself still work.

## What never gets in or out

- phase refuses to note what looks like a password, a key or a card number, and leaves such lines out when it reads your notes. It goes by the looks, so do not rely on it for secrets: a password manager is the place for them.
- A note with the tag `#private` (or `#özel`, `#gizli`), or with `phase: no` between the `---` lines at its top, is not read. Neither are folders called `private`, `özel` or `gizli`, and hidden ones.

## Limits

- Markdown files up to 512 KB each, 6,000 files and 24 MB together.
- It searches for words, without their endings, not for meaning: *birthday* does not find *born on*. Agents get around that by searching more than once.
