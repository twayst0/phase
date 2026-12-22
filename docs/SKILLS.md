# Skills

A skill is a note for the agent: a Markdown file that says how a certain kind of job is done well. When a sentence contains one of its words, phase gives the note to the agent together with the task.

A skill is not a program. It cannot do anything the agent could not do; it saves it the guessing.

## Write one

1. Make the folder `%APPDATA%\phase\skills` if it is not there yet.
2. Put a file into it, for example `invoices.md`:

   ```markdown
   ---
   name: invoices
   title: Invoices of the month
   when: invoice, invoices, month end
   not: invoice address
   ---
   - New invoices arrive as PDF files in Downloads.
   - Move them to Documents\Invoices\<year>.
   - Name them like this: "2026-11-03 Power.pdf" (date on the invoice, then who sent it).
   - A file of that name is already there: keep both.
   ```

3. Save it. No restart is needed.
4. Say something with one of its words: *sort this month's invoices*.

## The fields

| Field | |
|---|---|
| `when` | **Needed.** Words and phrases, separated by commas, in any language. One of them in the sentence is enough. |
| `name` | A short name. A skill of yours with the name of a built-in one takes its place. Left out: the file name. |
| `title` | What people see in the settings. Left out: the name. |
| `title.tr` | The same in Turkish. |
| `not` | Words that keep the skill out, even when one from `when` fits. |

Below the second `---` comes the text, up to 4,000 characters. Everything longer is cut off.

How phase chooses:

- Upper and lower case do not matter, nor do Turkish letters (`çiz` and `ciz` are the same).
- A word of four letters or more also fits with an ending: `invoice` fits *invoices*. A phrase fits only as it stands.
- More and longer hits win. Your own skills go before the built-in ones.
- A task gets at most two skills.
- phase reads up to 60 files from the folder. `README.md` is left out.

## What makes a good one

- **Short.** Five to ten lines. The agent reads all of it in every turn.
- **What it cannot see.** Where your files are, how you name them, which account, what "finished" means. How to click it knows already.
- **Words, not places.** "Click *Export*" works tomorrow; "click at 840, 212" does not.
- **Keys where there are some.** `ctrl+l`, `f2` and `ctrl+shift+n` are quicker and surer than menus.
- **Say what must not happen.** "Never delete", "ask before you overwrite", "do not send, only write the draft".
- **Precise words after `when`.** `file` fits half of all sentences; `invoice` fits the right ones.

Do not write passwords, card numbers or addresses into a skill: its text goes to the provider of your agent.

## Things a skill can use

The agent works with phase's actions, so a skill may name them:

- **Again and again.** `{"type":"repeat","actions":[{"type":"key","keys":"pagedown"}],"until":"End of results"}` runs a pattern without asking the model each time. It ends by itself when the words appear, when the time is up, or when nothing on the screen changes any more.
- **A closer look.** `look` gives the agent a part of the screen in full resolution, for small print and boards of games.
- **Asking.** `ask` puts a question with two to four answers on the screen.
- **The answer.** `answer` shows a text and reads it aloud.

All actions: [PROMPTS.md](PROMPTS.md#h-a-system-prompt-for-using-phase-from-outside).

## The built-in ones

`compare`, `drawing`, `feeds`, `files`, `forms`, `games`, `media`, `messages`, `research`, `spreadsheets`, `windows-settings`, `writing`

They are in [`skills/`](../skills). To change one, copy it to your own folder and keep its `name`.

## When it does not work

- **Nothing happens differently.** Look into `%LOCALAPPDATA%\phase\logs\phase.log` for `skills:`. It names the skills a task got, and files that have no `when:` line or no text.
- **It never fires.** A sentence phase knows itself (*open spotify*) does not go to the agent, so no skill is used.
- **It fires too often.** Take longer phrases for `when`, or add `not`.

## Share one

Open a [skill issue](https://github.com/twayst0/phase/issues/new?template=skill.yml) or a pull request that adds a file to `skills/`. Built-in skills should work for everybody, so leave out your own folders and names. Your data in it would be public.
