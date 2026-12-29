# Malleable Notes

[skip reading check the site](https://isaacsomething.github.io/malleable-notes/)

A note app that rewrites its own interface when you ask it to.

Tell your AI "add a Kanban board for my tasks" or "give it a warm sepia theme," and the app changes
while you watch. Don't like it? Undo it , no harm done.

Everything runs on your own computer. Your notes stay there too. No account, no server.

This is a personal project, not a product , read [This is just an experiment](#this-is-just-an-experiment)
before you trust it with anything that matters.

[![Screenshot of Malleable Notes](/docs/screenshot.png)](/docs/screenshot.png)

[![Screenshot of Malleable Notes](/docs/screenshot-02.png)](/docs/screenshot-02.png)

## What it does

Write notes, search them, drop pictures or files onto them (up to 50 MB each) , it all saves itself
as you go. Pictures sit right where you put them; other files are listed under the note.

Nothing is really gone. Deleted notes land in the Trash, and the app quietly keeps earlier versions
of a note as you edit (**File → Trash**, **File → Note History**).

The interesting part is Ctrl+K. It opens an AI panel where you just describe what you want , a new
feature, a different look, whatever , and watch it happen. Paste a screenshot if that's easier than
words. Every change the AI makes is saved as its own version, so if something goes wrong,
**UI → Revert Last UI Change** puts it back exactly as it was. None of this ever touches your actual
notes.

You can also just talk to your notes , "what did I write about the garage last week?" , give the app
its own name, pick a Light, Dark or Reading theme, and ask for reminders (notifications show up while
the app is open). If you've got Whisper or a voice like Kokoro running locally, under **AI → Local
Models**, you can ask the AI to wire up dictation or a read-aloud button. Both stay entirely on your
machine.

## For developers

The core is Rust with Tauri 2, notes stored in SQLite. The part the AI rewrites is plain HTML, CSS
and Alpine.js, with no build step.

To build it yourself you need [Rust](https://rustup.rs) 1.90 or newer, and on Windows, Microsoft's
WebView2 (already on Windows 11). In the project's folder:

```sh
cargo run -p malleable-notes   # build and start the app
cargo test                     # run the tests
```

To make an installer (it ends up in `target/release/bundle/`):

```sh
cargo install tauri-cli --version "^2" --locked
cargo tauri build
```

## Installing it

Windows only for now , built and tested on Windows 11. macOS and Linux haven't been tried.

1. Grab the file ending in `-setup.exe` from the
   [Releases page](https://github.com/IsaacSomething/malleable-notes/releases).
2. Run it. It installs for your account only, no administrator needed.

Windows will probably warn "Windows protected your PC," since the installer isn't signed. If the
file came from that page, click **More info → Run anyway**.

To update, just run a newer installer. Your notes, and whatever your AI built, stay , even if you
uninstall. [Release notes](RELEASE_NOTES.md) say what changed in each version.

One extra bit: when a new version fixes something in the app's own screens, that fix is merged into
your copy automatically the first time it starts. If your AI had touched the same part, the AI panel
opens with a request asking it to bring the fix in , read it, then send it. It counts as one change,
so **UI → Revert Last UI Change** can take it back too.

## Connecting an AI

The app doesn't ship with one. You bring your own, and the welcome screen looks for what you already
have.

| Want...                                  | Use                                                        |
| ---------------------------------------- | ---------------------------------------------------------- |
| Something free, running on your computer | Ollama or LM Studio                                        |
| A coding assistant you already have      | Claude Code, Gemini CLI or Codex                           |
| A cloud service with your own API key    | OpenAI, Anthropic, Google Gemini, OpenRouter, Groq, others |

A heads-up from testing: local models are decent at answering questions about your notes, but they
struggle with actually changing the app. Cloud models are a lot more reliable for that. New to
Ollama? **AI → Local Models** walks you through it. Claude Code and Codex also need
[Node.js](https://nodejs.org). Cloud services may cost you money to use.

Change your mind any time from **AI → Set Up AI**.

## Handy keys

| Keys         | What they do                                                      |
| ------------ | ----------------------------------------------------------------- |
| Ctrl+K       | Open or close the AI panel                                        |
| Ctrl+N       | New note                                                          |
| Ctrl+Shift+Z | Undo the last change to the app (when you're not typing in a box) |
| F5           | Reload the screen                                                 |
| Esc          | Stop the AI (while you're in its panel)                           |

On a Mac, use Cmd instead of Ctrl.

## If something breaks

The menus live outside whatever the AI touches, so they always work:

- **UI → Revert Last UI Change** undoes the last change.
- **UI → Restore Version** goes back to an earlier one.
- **UI → Reset to Default UI** brings back the original app.

None of these ever touch your notes.

## Notes, privacy, and where things live

Everything is in a `.malleable-notes` folder in your home folder (**File → Open Data Folder**). If
the app won't start, it tells you why , `app.log` in that folder has the details if you need them.

Deleting a note sends it to the Trash, not oblivion; it stays until you empty it. The app also keeps
earlier versions of a note as you edit, before any change that removes much of it. Screens your AI
builds can't empty the Trash or erase that history. Attached files live in an `attachments` folder
nearby , taking one out of a note leaves it on disk until the note itself is gone for good.

The app backs up your notes (and attachments) every day and keeps the last seven. Today's copy
refreshes as you write, so it's rarely more than about 15 minutes stale. **File → Restore a Backup**
rolls things back to one of those days, and keeps what you had just before, so you can change your
mind. Backups live on the same computer though , for a copy elsewhere, use **File → Export Notes**,
which writes plain text files and your attachments.

**File → Import Notes** brings an export back in, or turns Markdown and text files from elsewhere
into notes (without the pictures they link to). It shows you what it found before anything is added,
and never overwrites a note you already have.

As for what the AI actually sees: your requests and the app's own files, always. The text of your
notes, only when it reads them to answer you , by default a local AI can do that right away, and any
other AI asks first (change this in the AI settings; Ollama's "cloud" models count as any other AI,
since they aren't really running on your machine). An AI that isn't allowed to read your notes also
gets told less when something errors out, since an error message might quote a note , it may be
slower to fix its own mistakes as a result. And if an outside AI tool reads your notes and then tries
to change the app, you're asked first, since a note could contain instructions you never wrote.

None of this is a locked door, to be clear, just a speed bump. An AI that's allowed to change the app
is writing code that runs right next to your notes, and one that set out to cheat could still get
pieces of them out.

The screens the AI builds are blocked from reaching the internet , tested on Windows, not yet on
macOS or Linux. Voice models (dictation or read-aloud) have to run on your own computer too, by a
program or a local address like `127.0.0.1`; recordings and generated audio are deleted once used and
never sent anywhere else. Setting up something like Kokoro means running one command yourself in a
terminal , the app won't download anything on its own.

API keys are stored as plain text in `secrets.toml` in the data folder.

## A few extras

- Click a note's name in an AI answer to open it straight away.
- **Help → Ideas to Build** has a list of things worth asking for, each with a ready-made prompt you
  can copy or drop straight into the AI panel.
- **UI → Libraries** lets the AI pull in ready-made code , charts, 3D graphics, that kind of thing.
  Only add ones you trust, since a library can read your notes too.
- The **AI** menu has copy-paste setup snippets for connecting other AI tools, like Claude Desktop or
  Cursor.

## This is just an experiment

The honest version: local models still hit real limits when it comes to adding features or changing
how the app looks. Cloud models are a lot more capable , most of the time, one prompt is enough to
get what you wanted. I've mostly tried Claude, Gemini and Qwen, so your results may vary; I'm running
an RTX 3060 with the context length capped at 16,384 tokens.

This is a side project I built for fun, to see what I could make , not a product. No support, no
roadmap, no subscription.

## License

Malleable Notes is free software under the
[GNU General Public License, version 3 or later](LICENSE). You can use it, change it and share it. If you share a
copy, changed or not, you have to give the people you share it with the source code and the same license. There is
no warranty.

[![Copyleft](/docs/copyleft.png)](/docs/copyleft.png)
