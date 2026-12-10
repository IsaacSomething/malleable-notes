# Malleable Notes

A note app you can reshape by asking.

Tell your AI "add a Kanban board for my tasks" or "give it a warm sepia theme", and the app changes
while you watch. Don't like the result? Undo it.

Your notes are stored on your own computer. There is no account.

Read [this-is-just-an-experiment](#this-is-just-an-experiment) before you trust it with anything important.

[![Screenshot of Malleable Notes](/docs/screenshot.png)](/docs/screenshot.png)

## What you can do

- **Write notes.** Search them. They save by themselves.
- **Add pictures and files.** Paste them into a note or drop them on it (up to 50 MB
  each). Pictures show where you put them; double-click one to open it. Other files are listed under
  the note. If you changed the app before this was added, ask your AI to add attachments.
- **Get things back.** Deleted notes go to the Trash, and earlier versions of a note are kept. See
  **File → Trash** and **File → Note History**.
- **Add Markdown or links if you want them.** Notes start as plain text. Ask your AI for a Markdown
  preview or clickable links. Before a link opens in your web browser, the app shows you the address
  and asks.
- **Change the app.** Press Ctrl+K and describe what you want. You can paste a screenshot to show
  what you mean.
- **Ask about your notes.** "What did I write about the garage last week?"
- **Undo what the AI did.** Every change it makes to the app is saved as a version.
- **Make it yours.** Give the app your own name and pick a Light, Dark or Reading theme.
- **Get reminders.** Ask the AI to add them. Notifications appear only while the app is open.
- **Dictate with your own Whisper.** If you have Whisper on your computer, add it under **AI → Local Models**,
  then ask your AI to add dictation. What you say is turned into text on your computer and goes nowhere else.
- **Read your notes aloud, in a voice you choose.** Add a voice such as Kokoro under **AI → Local Models**, listen to
  the voices and pick one, then ask your AI to add a Read aloud button. It runs on your computer, so your notes are
  never sent anywhere to be read out.

## Install

The app is for Windows. It is made and tested on Windows 11; macOS and Linux haven't been tried.

1. Download the file ending in `-setup.exe` from the
   [Releases page](https://github.com/IsaacSomething/malleable-notes/releases).
2. Run it. It installs for your account only, with no administrator password.

The installer isn't signed yet, so Windows may say "Windows protected your PC". If the file came from
that page, choose **More info**, then **Run anyway**.

To update, run a newer installer. Your notes, and the changes your AI made to the app, stay. They
stay if you uninstall, too. [Release notes](RELEASE_NOTES.md) say what is in each version.

## Connect an AI

The app doesn't come with an AI. You connect your own, and the welcome screen looks for what you
already have.

| If you want                               | Use                                                           |
| ----------------------------------------- | ------------------------------------------------------------- |
| Something free that runs on your computer | Ollama or LM Studio                                           |
| A coding assistant you already have       | Claude Code, Gemini CLI or Codex                              |
| An online service, with your own API key  | OpenAI, Anthropic, Google Gemini, OpenRouter, Groq and others |

- Local models are good at answering questions about your notes, but in testing they struggled to
  change the app. For changing the app, a cloud model works much better.
- New to Ollama? **AI → Local Models** walks you through it.
- Claude Code and Codex also need [Node.js](https://nodejs.org).
- Online services may charge you for use.

You can change this at any time from **AI → Set Up AI**.

## Handy keys

| Keys         | What they do                                                      |
| ------------ | ----------------------------------------------------------------- |
| Ctrl+K       | Open or close the AI panel                                        |
| Ctrl+N       | New note                                                          |
| Ctrl+Shift+Z | Undo the last change to the app (when you're not typing in a box) |
| F5           | Reload the screen                                                 |
| Esc          | Stop the AI (while you're in its panel)                           |

On a Mac, use Cmd instead of Ctrl.

## If a change breaks something

The menus aren't part of what the AI edits, so you can still use them:

- **UI → Revert Last UI Change** undoes the last change.
- **UI → Restore Version** goes back to an earlier one.
- **UI → Reset to Default UI** brings back the original app.

None of these touch your notes.

## Your notes and privacy

**Where things are.** Everything is in a folder called `.malleable-notes` in your home folder
(**File → Open Data Folder**).

**If the app won't start,** it says why. The file `app.log` in that folder has the details, to send
with a report.

**Trash and history.** Deleting a note moves it to the Trash, where it stays until you empty it.
While you edit, and before a change that removes much of a note, the app keeps the earlier version.
The screens your AI builds can't empty the Trash or erase that history.

**Attached files** are kept in the `attachments` folder there. Taking one out of a note leaves it on
disk; it is removed once you remove the note for good.

**Backups.** The app keeps a daily copy of your notes, with their attached files, and holds on to the
last seven. Today's copy is made again while you write, so it is at most about a quarter of an hour
behind. **File → Restore a Backup** takes your notes back to how one of them has them, and keeps
what you had just before, so you can change your mind. Backups sit on the same computer, so for a copy
to keep elsewhere use **File → Export Notes**, which writes ordinary text files and your attachments.

**Import.** **File → Import Notes** brings back an export, with its dates and attached files, or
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

**Your voice.** The voice model you add under **AI → Local Models** has to be on your computer: a program, or a
server at an address like `127.0.0.1`. A recording is handed to it, deleted when it has been read, and never sent to
an AI or anywhere else. The screens your AI builds can use it, but only you can choose which model it is.

**Reading aloud.** The voice you add under **AI → Local Models** has to be on your computer too. The text of a note is
handed to it, and what it makes is played and then forgotten. Setting up Kokoro asks you to run one command in a
terminal, which installs a small package into a private folder in the data folder and downloads the model (about 350 MB)
from GitHub; the app does not do that for you, and it checks what was downloaded.

**API keys** are saved as plain text in `secrets.toml` in the data folder.

## Extras

- Ask the AI panel about your notes and click a note's name in the answer to open it.
- **Help → Ideas to Build** has things to try asking for. Each comes with a ready-made prompt: copy it,
  or put it straight into the AI panel, change what you like and send it.
- **UI → Libraries** adds ready-made code, for charts or 3D graphics for example, that the AI can
  use. A library can read your notes, so only add ones you trust.
- The **AI** menu has setup text you can copy to let another AI tool, such as Claude Desktop or
  Cursor, change the app too.

## For developers

The core is written in Rust with Tauri 2 and stores notes in SQLite. The part the AI changes is plain
HTML, CSS and Alpine.js, with no build step.

To build it yourself you need [Rust](https://rustup.rs) 1.90 or newer, and on Windows Microsoft's
WebView2 (Windows 11 has it). In the project's folder:

```sh
cargo run -p malleable-notes   # build and start the app
cargo test                     # run the tests
```

To make an installer (it ends up in `target/release/bundle/`):

```sh
cargo install tauri-cli --version "^2" --locked
cargo tauri build
```

## This is just an experiment

I have found that there are still a lot limitations using local models with adding features and changing the style of the application.
Cloud models seem to be a lot more capable and most of the time one shot prompts are enough to get the desired result. I have
only used Claude, Gemini and QWEN so results may vary. I also only have a RTX 3060 and set the context length set at 16,384 tokens.

This is just an experiment, this is not a product, there is no support, there is no subscription.

## License

Malleable Notes is free software under the
[GNU General Public License, version 3 or later](LICENSE). You can use it, change it and share it. If you share a
copy, changed or not, you have to give the people you share it with the source code and the same license. There is
no warranty.

[![Copyleft](/docs/copyleft.png)](/docs/copyleft.png)
