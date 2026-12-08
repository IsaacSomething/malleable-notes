# Malleable Notes

A note app you can reshape by asking.

Tell your AI "add a Kanban board for my tasks" or "give it a warm sepia theme", and the app changes
while you watch. Don't like the result? Undo it.

Your notes are stored on your own computer. There is no account.

## What you can do

- **Write notes.** Search, pin and archive them. They save by themselves.
- **Add pictures and files.** Paste them into a note, drop them on it or press **Attach** (up to 50 MB
  each). Pictures show where you put them; double-click one to open it. Other files are listed under
  the note. If you changed the app before this was added, ask your AI to add attachments.
- **Get things back.** Deleted notes go to the Trash, and earlier versions of a note are kept. See
  **File → Trash…** and **File → Note History…**
- **Add links.** Write `[words](https://example.com)` or paste an address, then press **Preview** to
  click it. The app shows you the address and asks before your web browser opens it. If you changed
  the app before links were added, ask your AI to add a Markdown preview.
- **Change the app.** Press Ctrl+K and describe what you want. You can paste a screenshot to show
  what you mean.
- **Ask about your notes.** "What did I write about the garage last week?"
- **Undo what the AI did.** Every change it makes to the app is saved as a version.
- **Make it yours.** Give the app your own name and pick a Light, Dark or Reading theme.
- **Get reminders.** Ask the AI to add them. Notifications appear only while the app is open.

## Run it

The app is developed on Windows. It is meant to work on macOS (14 or newer) and Linux too, but those
are less tested.

You need [Rust](https://rustup.rs) 1.90 or newer. Windows also needs Microsoft's WebView2, which
Windows 11 already has.

Download this project, open a terminal in its folder and run:

```sh
cargo build
cargo run -p malleable-notes
```

The first build takes a while.

To make an installer instead (it will be in `target/release/bundle/`):

```sh
cargo install tauri-cli --version "^2" --locked
cargo tauri build
```

## Connect an AI

The app doesn't come with an AI. You connect your own, and the welcome screen looks for what you
already have.

| If you want | Use |
| --- | --- |
| Something free that runs on your computer | Ollama or LM Studio |
| A coding assistant you already have | Claude Code, Gemini CLI or Codex |
| An online service, with your own API key | OpenAI, Anthropic, Google Gemini, OpenRouter, Groq and others |

- New to Ollama? **Help → Set Up Ollama…** walks you through it.
- Claude Code and Codex also need [Node.js](https://nodejs.org).
- Online services may charge you for use.

You can change this at any time from **AI → Set Up AI…**

## Handy keys

| Keys | What they do |
| --- | --- |
| Ctrl+K | Open or close the AI panel |
| Ctrl+N | New note |
| Ctrl+Shift+Z | Undo the last change to the app (when you're not typing in a box) |
| F5 | Reload the screen |
| Esc | Stop the AI (while you're in its panel) |

On a Mac, use Cmd instead of Ctrl.

## If a change breaks something

The menus aren't part of what the AI edits, so you can still use them:

- **UI → Revert Last UI Change** undoes the last change.
- **UI → Restore Version** goes back to an earlier one.
- **UI → Reset to Default UI…** brings back the original app.

None of these touch your notes.

## Your notes and privacy

**Where things are.** Everything is in a folder called `.malleable-notes` in your home folder
(**File → Open Data Folder**).

**Trash and history.** Deleting a note moves it to the Trash, where it stays until you empty it.
While you edit, and before a change that removes much of a note, the app keeps the earlier version.
The screens your AI builds can't empty the Trash or erase that history.

**Attached files** are kept in the `attachments` folder there. Taking one out of a note leaves it on
disk; it is removed once you remove the note for good.

**Backups.** The app keeps a daily copy of your notes, with their attached files, and holds on to the
last seven. **File → Restore a Backup…** takes your notes back to how one of them has them, and keeps
what you had just before, so you can change your mind. Backups sit on the same computer, so for a copy
to keep elsewhere use **File → Export Notes**, which writes ordinary text files and your attachments.

**Import.** **File → Import Notes…** brings back an export, with its dates and attached files, or
turns Markdown and text files from elsewhere into notes (without the pictures they link to). It shows
what it found before adding anything, and never replaces a note you already have.

**What the AI sees.** Your requests and the app's own files go to the AI you connected. The text of
your notes goes to it when it reads them to answer you. By default, an AI on your computer can do
that straight away and any other AI asks you first. You can change this in the AI settings. Ollama's
"cloud" models run on Ollama's servers, so they count as any other AI.

An AI that may not read your notes is also told less when the app has an error, because an error
message can quote a note. It may take longer to fix its own mistakes.

If an AI tool you connected from outside reads your notes and then wants to change the app, the app
asks you first, since a note can contain instructions you did not write.

This setting is not a locked door. An AI that is allowed to change the app writes code that runs next
to your notes, and one that set out to cheat could still get pieces of them out.

**Internet.** The screens the AI builds are blocked from reaching the internet. This has only been
tested on Windows.

**API keys** are saved as plain text in `secrets.toml` in the data folder.

## Extras

- **Help → Ideas to Build…** has things to try asking for.
- **UI → Libraries…** adds ready-made code, for charts or 3D graphics for example, that the AI can
  use. A library can read your notes, so only add ones you trust.
- The **AI** menu has setup text you can copy to let another AI tool, such as Claude Desktop or
  Cursor, change the app too.

## For developers

The core is written in Rust with Tauri 2 and stores notes in SQLite. The part the AI changes is plain
HTML, CSS and Alpine.js, with no build step. Run the tests with `cargo test`.
