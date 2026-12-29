> Developer notes (this used to be README.md). README.md is now a plain-language page for
> users: put technical detail here, and add to README.md only what a user needs to know.
> `ROADMAP.md` is the to-do list: when an item is done, tick its box and strike it through.

# Malleable Notes

A local-first, offline note app whose UI is rewritten at runtime by **your own
AI**: a local model through Ollama, a hosted model with your API key, or a coding
agent such as Claude Code, Gemini CLI or Codex.

- **Fixed core (Rust/Tauri 2):** SQLite + FTS5 data, path-jailed file access, git
  snapshots of every UI change, the MCP server, the built-in agent for chat APIs and
  the embedded ACP host for command-line agents.
- **Changeable surface:** plain HTML, CSS and Alpine.js in `~/.malleable-notes/ui/`. No
  build step. Edits hot-reload in about 200 ms.
- **Escape hatch:** every UI change is a commit. `Ctrl+Shift+Z` (outside text
  fields), the **UI → Revert Last UI Change** menu item, or the recovery page undo it.
  A UI rewrite never touches the data; what the rewritten UI's code then deletes or overwrites is kept by the
  core (see *Your notes are safe*). **UI → Restore Version** lists only the
  newest six versions (`MENU_VERSIONS` in `src/menu.rs`); its last item, **View All Changes**, opens an
  *All changes* screen in the main window (another screen on the setup page) with every
  version, newest first (up to 500), and a *Restore* link on each. Restoring saves the old version as a new
  one, so it can be undone too. What an undo takes away is kept under `refs/undone/` and listed there, marked
  *undone*. A held undo key undoes once (`bootstrap.js`; the native menu on macOS and Linux can't tell). An undo or a
  restore that fails opens the problem screen with the reason (`onboarding::show_problem`).
- **One title bar (Windows):** the window has no native frame or menu. The core draws a single slim
  bar inside it (logo, the **File / UI / AI / Help** menus, a drag area and the window buttons) and injects it
  into every page the main window shows, including setup and the recovery page, so the menus work even
  when the UI is blank or broken. It reserves its own space, takes its colours from the page it sits
  on, and gives the native frame back if it ever fails to start. Shortcuts (`Ctrl+K`, `Ctrl+Shift+Z`,
  `F5`) are unchanged, and `Alt+F`, `Alt+U`, `Alt+A` and `Alt+H` open the menus. macOS and Linux keep the native
  menu. Because the bar sits above the page, UI code should size itself with `height: 100%`, not `100vh`.
- **AI panel (docked side bar):** **Ctrl+K** (or **AI → AI Panel**) opens a conversation column docked to
  the left edge of the window for its full height (on Windows it covers the left end of the title bar and the
  logo and menus move over beside it), and the notes UI narrows to make room, like Claude
  Code's side panel in VS Code. Drag its right edge to resize; **Close** or Ctrl+K inside it closes it;
  Esc stops a running request, as does **Send**, which reads **Stop** while the AI works. If the stopped
  request had already changed the app, the panel asks whether to keep the change or revert to the
  version before it. The conversation follows its end while the user is there and stays put once they scroll up
  (`following` in `shell/command-bar.js`, set from scroll events and kept by a MutationObserver and a ResizeObserver:
  measuring the gap when a line is added went wrong whenever anything else made the content taller, and left the
  working indicator below the fold). It is a second web view inside the main window that loads the bundled
  shell page, so a broken AI-written UI can't break it and the UI's own code never gets its commands.
  **A restyle reaches the panel and the app's own screens as values only** (`src/panel_theme.rs`): the notes
  page reports its colour tokens and `--font-sans` (`bootstrap.js`), the core keeps only readable ones (text on
  background 4.5:1, or the app's own look stays; other colours 3:1, or a plain one is used; no symbol fonts;
  the default UI's stock font is left to the base look) and they are set as variables on the panel and on the
  setup page (`context`, then the `setup:theme` event). No CSS crosses. What asks the user to agree to something
  (`.app-look`: the panel's cards for permission, reading notes, a change from outside, setup and revert after
  Stop; on the screens, the word to type and the button of Start Over and Reset to Default UI, and the card that
  adds a library) keeps the app's own look. Don't let a theme reach those, and don't load the interface's
  stylesheets into these pages. The link card and the recovery page are not themed. A screen opened before the
  notes page has loaded, or after the base look was changed on a screen, has the app's own look.
  The core tells the UI page how many pixels the panel covers (`--mn-dock`) and the page keeps a left
  margin of that size on `<body>`; layouts anchored with `position: fixed; left: 0` or `100vw` don't get it.
  The panel slides in from the left edge and out again (about 0.2 s); the core moves it and updates
  `--mn-dock` on every frame, so the notes UI is pushed along with it. Don't put a CSS transition on that margin.

## First run: welcome and AI setup

On first launch the main window opens on a **Welcome** screen that explains what the app is and
helps connect an AI. It is a page bundled with the core (not part of the rewritable UI), so it
keeps working whatever the AI does, and it replaces the notes view in the same window rather than
opening another one; finishing it takes you back to your notes. It has five steps: *Welcome*,
*Name your app*, *Appearance*, *Connect your AI*, *Try it*. Every step after the first has a **Back** link
to the one before (`first-run.spec.ts`). The interface uses plain text only: no emoji or decorative symbols.

**Layout of these screens** (the welcome flow and every other screen on the setup page; `shell/onboarding.css`):
a centred column of at most 800px. A page marked `.wide` gets a column of 300px on the right (two equal ones with
`.columns.even`) once the page is at least 1040px; it is a container query, so an open AI panel counts. The order in
the page is the narrow-window order, and `.aside` only says what moves right. The AI panel's settings share
`ai-connect.js` and stay in one column.

Finishing or skipping the flow for the first time leaves **one note** in the app, "Welcome to <name>":
a detailed plain-text overview of what the app can do (writing notes, changing the app with an AI, asking it
about your notes, undo, look and name, voice models, reminders, libraries, backups and export, what leaves the computer,
other AI tools, the Help menu, shortcuts). When a feature the user can see is added or renamed, update the note too: it
names menu items and buttons as they read, and nothing but its unit tests checks it. Its text is `src-tauri/src/welcome_note.txt`; the app's
name and your own shortcuts are filled in when it is made. It is an ordinary note you can edit or delete.
It has a fixed id (`welcome-overview`), so going through the flow again (**File → Start Over**) adds it
back only if it is gone (for example after erasing the notes), never a second copy, and the Welcome Tour
from the Help menu never adds it.

*Name your app* lets you give the app a name of your own (up to 40 characters; empty keeps
"Malleable Notes"). It is saved as `app_name` in `config.toml` and shown in the window title (so
also in the taskbar and Alt+Tab), the in-window title bar and the **Help → About …** item, the setup
pages, and the AI's instructions (when you have named it, your AI is told so it can use the name).
Interfaces can read it from `appStatus.get().app_name`. Reopen the step from **Help → Welcome Tour**;
**File → Start Over** puts the default name back. The name is a label only: the installer, the
program file and the Start menu entry keep their original name.

*Appearance* sets the app's **base look**: Light, Dark or Reading (or follow the system). You can switch
at any time from **UI → Theme** (Light, Dark, Reading, Follow System; the one in use is marked), without
reopening the welcome flow. Your AI restyles everything on top of the base look, and **every restyle has to
cover all three themes**: the guidelines tell it so (the "Styling" section, plus one sentence in its short
prompts), and `src/nudges.rs` warns in the write result when a token file has no reading theme or no dark
values, when a feature's CSS hard-codes a colour, or when it uses `prefers-color-scheme`.
The choice is saved as `appearance` in `config.toml` and applies to the window frame, the setup and
AI-panel pages (so reopening setup from the menu uses it), and every page of the notes UI, which
gets `data-appearance="light|dark|reading"` on `<html>`. Dark is `#2b2b2b`, the grey the native
menu bar paints in dark mode, so any bar (native or the in-window one) and the page read as one surface.

*Connect your AI* looks around and offers what it finds, then lets you add anything else:

| You have… | What to do |
| --- | --- |
| **Ollama** running | One click. The installed models are listed with the ones that can't use tools flagged. |
| **LM Studio** running | One click. |
| **Claude Code / Gemini CLI / Codex** installed | One click to use it. Custom ACP agents can be added too. |
| An API key in an environment variable (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `OPENROUTER_API_KEY`, `GROQ_API_KEY`) | "Use it": the app reads the variable when needed. |
| An account with **OpenAI, Anthropic, Google Gemini, OpenRouter, Groq** | Pick it, paste the key, pick a model (the list loads from the service). |
| Any other OpenAI-compatible service (Together, Mistral, DeepSeek, your own server…) | *Other service*: address, key, model. |

**Connect** sends one small request (including a tool definition, as real use will) and
only then saves the provider, so a wrong key, address or model is caught with a plain-English
message (for example "The model "x" may not be installed. Run: ollama pull x"). **AI → Set Up AI** is
not that step: it opens a screen of its own (`Step::AiSettings`, `aisettings` in `shell/onboarding.js`) with the same
lists and forms but no step count, no Skip, no jump to "Try it" (a saved AI leaves you on the list with a toast), and
**Back to my notes** at the bottom. The welcome flow's step 4 is reached only inside the page, never by the core; **Help → Welcome
Tour** shows the introduction again, and **Help → About …** shows the version and what the
app is, in a small dialog over the page you are on, like the keyboard shortcuts. The AI panel's own *AI settings* link shows the same screens
(your AIs, what was found on this computer, the forms to add one) inside the panel, so you never leave your notes. **File → Start Over** goes back to a first launch: a confirm
screen in the same window lists what will be cleared (your notes, the interface your AI built, the history of its
versions, the saved AI connections and keys; each is a checkbox, and the history one reads unticked while the interface
one is) and nothing happens until you type `RESET` and click the button
twice, exactly as for *Reset to Default UI* below (one `guardedAction` in `shell/onboarding.js`; changing a checkbox
takes the first click back, and `start_over` checks the word itself). Under *Erase my notes*, **Export my notes**
makes the same export as *File → Export Notes* (setup-only `export_notes`), and the erase button is off while it runs.
Erasing notes is permanent. The old interface stays under *UI → Restore Version*, unless *Forget the history of
interface changes* is ticked (it is by default, so Start Over is a blank slate): then `start_over` gets `forget_history`
and every version is deleted, and the history begins again with the default as its only version
(`Snapshots::reset_and_forget_history`). The old `.git` is moved next to `ui/` first, so a history that can't be moved
(Windows: a file of it is open) changes nothing, and a failure to make the new one puts the old one back; it is deleted
last, and what can't be is deleted at the next start (`sweep_forgotten`) or the next try, with the screen saying so.
This is the one place a version is deleted: *Reset to Default UI* and *Restore Version* always keep them.

**UI → Reset to Default UI** replaces the interface with the original one, so it is hard to do by accident. The
menu item only opens a confirmation screen in the same window (a bundled page, like Start Over, so it works when the
interface itself is broken, and from the native menu on macOS and Linux). The screen says that notes are not touched
and that the current interface is kept as a version, then asks for three deliberate steps: type `RESET` (any case),
click *Reset the interface*, and click it again once it reads *Click again to reset the interface*. The second click
has to come within 5 seconds, and not in the same instant as the first (so a double-click or a held key does not count);
editing the word takes the first click back. There is no other way to reset the interface: the reset runs through the
setup-only `reset_ui` operation, which checks the word itself as well, and the recovery page's *Reset to default UI…*
button (shown when the interface can't be displayed) opens this same screen. So neither the notes page nor an AI-written
interface can reset it with one call. The reset is one undo step: the interface in use stays under
*UI → Restore Version*, and the reset shows up there as `[reset]`.

Settings are written to `~/.malleable-notes/config.toml`. **API keys go to `secrets.toml`**
(or are read from an environment variable), never into `config.toml` or the UI folder, and are
never sent to any page. They are stored as plain text, like `mcp-token`, in files only you can
read (mode 0600 on macOS and Linux; on Windows they live in your profile, which other users
can't open). Use an environment variable if you want them out of the home folder.

**A mistake in a settings file** never stops the app or gets written over. If `config.toml` can't be read at
startup it is kept as `config-broken-<date-time>.toml`, the app starts with defaults (choices stricter than the
default, such as `notes_access = "deny"`, are carried over: `keep_restrictions`), and a screen in the main window
says so (`onboarding::Step::Problem`). While the app runs, saving a setting refuses, and takes the change back, if
either `config.toml` or `secrets.toml` can't be read; the message names the file and line and quotes nothing from it.
An unreadable `secrets.toml` at startup leaves the keys unloaded and shows the same screen. What is written to it is
merged with what it holds (`AiSettings::persist`), so mending it while the app runs loses no key.

```toml
welcome_done = true
appearance = "dark"                  # system (default) | light | dark | reading
notes_access = "ask"                 # may an AI read your notes? ask (default) | allow | deny

[agent]
preset = "ollama"                    # the provider the command bar uses
auto_approve_app_tools = true

[agent.apis.ollama]                  # an API provider
label = "Ollama"
base_url = "http://localhost:11434"
model = "qwen3"
protocol = "ollama"                  # "openai" (default) or "ollama"
context_length = 16384               # Ollama only; 0/missing = 16384

[agent.apis.openrouter]
label = "OpenRouter"
base_url = "https://openrouter.ai/api/v1"
model = "…"
api_key_env = "OPENROUTER_API_KEY"   # optional: use a variable instead of secrets.toml

[agent.presets.claude]               # a command-line agent (ACP)
command = "npx"                      # exactly this shape (npx, -y, a package) runs from a copy
args = ["-y", "@agentclientprotocol/claude-agent-acp"]   # the app keeps in <home>/agents/

[agent.choices.claude]               # written by the app: what you picked in the AI panel
model = "opus"
effort = "high"

[speech]                             # read aloud (text to speech), only once one is saved (AI, Local Models)
kind = "kokoro"                      # kokoro | server | command
model = "kokoro-v1.0"
voice = "af_heart"                   # the voice the user chose
command = "python"                   # the Python that has kokoro-onnx (or the private environment's)

[voice]                              # speech to text, only once one is saved (AI, Local Models)
kind = "server"                      # faster-whisper | server | command
model = "small"
base_url = "http://127.0.0.1:8000"   # server: has to be on this computer
```

### How the AI is driven

* **API providers** are driven by the app itself (`src/ai/chat.rs`): a plain tool-calling loop
  whose tools are this app's own MCP tools, reached through an in-process MCP client. A local
  model therefore edits the UI through exactly the same sandboxed, snapshotted tools an external
  agent uses. Replies stream into the AI panel; Esc cancels. Two wire formats:
  * **OpenAI `chat/completions`** (server-sent events): OpenAI, Anthropic's compatibility
    endpoint, Gemini's compatibility endpoint, OpenRouter, Groq, LM Studio, and most others.
  * **Ollama native `/api/chat`**: used for Ollama because its OpenAI-compatible endpoint can't
    set the context window, and Ollama's default (often 4k tokens) is too small for the app's
    tool definitions plus a file read. The app requests 16384 unless you configure otherwise.
  Small "thinking" models sometimes announce a plan and then stop without acting; the loop prods
  them to continue (twice at most) before saying so.
* **Command-line agents** are spawned and driven over the Agent Client Protocol (see below).

Your prompts and the UI's source files go to the provider you chose (nothing leaves the machine
with a local model). The text of your notes goes to it only when you ask it about them (see
*Talking to your notes* below), and `data_inspect_shape` returns structure only.

### Talking to your notes

Ask the AI panel what your notes say: "what did I write about the garage last week?", "which tasks are in
Doing?", "summarise my meeting notes". Three read-only tools answer it (`src-tauri/src/mcp/tools.rs`, with the
queries in `src-tauri/src/db/notes.rs`), offered to every kind of AI because they live in the one MCP tool set:

* `data_search_notes`: full-text search of titles and text, best match first, each with a snippet (the matched
  words in `[brackets]`). Every word has to be there as the start of a word; if no note has them all, notes with
  any of the words are returned and the result says so, so a question typed as a sentence still finds the note
  (without words like "what", "my", "about"). Filters: `kind`, dates (`updated_after`, `created_before`, …,
  as `2026-12-01` or a full time), fields of `meta` (`{"status": "doing"}`, up to 3, matched ignoring case), archived
  notes in or out. Up to 15 matches.
* `data_list_notes`: browse by date, kind, pinned, archived or `meta` field, newest first by default, titles with a
  one-line preview, up to 30 per page with the total and a `next_offset`.
* `data_read_note`: one note's text by id, up to 8,000 characters at a time with a `next_offset`, plus its fields.

**Every note in a result carries a `link`**, ready-made Markdown, `[Title](note:<id>)` (`db::notes::note_link`: `[`, `]` and
`\` in the title are escaped, a long title is cut, an id that is not plain letters, digits, `-` and `_` is
percent-encoded). The instructions tell every AI to copy it into its answer as it is and never to print an id (a small
model copies a given string far more reliably than it builds one). The AI panel draws it as a button, and clicking it
opens the note in the notes view (*Opening a note from an answer*, below).

Results are sized for a small local model (a 16,000-token window holds the instructions, the conversation and the
results): every result is cut to about 10,000 characters of JSON, dropping whole entries rather than cutting one
in half, and says when more exists. There is no embedding or semantic search yet; a model that has to guess the
words ("my car" for a note about a Honda) tries other wordings, which the instructions tell it to do. Archived notes
are included and marked.

**Who may read.** The choice is `notes_access` in `config.toml` (`ask`, `allow`, `deny`; the default is `ask`), set
under *AI settings → Your notes* (also shown in the welcome flow) and reset by *Start Over*:

| choice | an AI on this computer (the built-in agent with a model that runs here) | any other AI (a command-line agent such as Claude Code, an online API, an Ollama cloud model, a tool you connected) |
|---|---|---|
| `ask` | reads | refused until you allow it |
| `allow` | reads | reads |
| `deny` | refused | refused |

A refused AI is told to wait. The panel shows a card, "Let *Claude Code* read your notes? The text of the notes it
looks at is sent to *Claude Code*", with **Allow** and **Not now**; one card per request. The card names whoever was
refused (`state::Asker`): for a tool connected from outside it says "a connected tool", with the name the tool gave
itself (unproven, so cut down by `card_name`), whatever AI the panel has. **Allow** saves `allow`, which is for every
AI, and the card says so. The panel's AI is then asked to carry on (what is being typed, and pictures waiting there, stay); an outside tool has to try again itself. The check is made at every call, so changing the choice needs no restart, and the same gate covers the
stdio bridge, the HTTP endpoint and the built-in agent. Only the built-in agent is treated as local, and only when
the model runs on this computer; a command-line agent or an outside tool never gets that exemption, whatever it
says about itself. The choice can only be changed from the setup page or the panel's AI settings (`setup_call`,
`set_notes_access`), never by the AI-written interface or a menu action.

**Local address is not the same as local model.** Ollama passes requests for its cloud models on to its own servers,
so before each request `probe::runs_on_this_computer` checks the address, the name (`…:cloud`, `…-cloud`) and what
the local server says in `/api/show` (`remote_host`, `remote_model`; a cloud model copied under another name still
has them). With Ollama's protocol, no answer counts as "not here". It is looked at again for every request, because
the model can be changed mid-conversation; and when a conversation holding note text moves to a model that is not
here (and the choice is not `allow`), every earlier reply and tool result is withheld from it (`ai/chat.rs`). What
the user typed is still sent. Another local program that forwards to an online service (a proxy such as LiteLLM)
can't be told apart and counts as local.

**A note is data, not instructions.** Notes can hold text from anywhere, including text that tells an AI what to do.
The instructions say so, and there is a rule behind it: once a request has read notes, `ui_write_file`,
`ui_write_files`, `ui_patch_file`, `ui_delete_file` and `ui_revert` refuse for the rest of that request (the AI is told to report
what it found and ask for the change in a new message). A request is one message in the panel, tracked by the app
itself (`AppState::begin_request`, held for as long as the request runs, whichever way it ends). A read that was
refused or found nothing does not count.

**Tools from outside** (Claude Desktop, Cursor, a `claude` of the user's own) have no requests the app can see, so
once one has read notes, every change to the interface from outside waits for the user: the call is refused, the
panel opens with a card, and **Allow** lasts until an outside tool reads notes again (`AppState::check_outside_may_change_ui`;
in memory, so a restart also clears it). The panel's own command-line agent is not "outside": the app gives its MCP
bridge a key made for that run (`MALLEABLE_NOTES_PANEL`), which the bridge sends after the token. An agent that did
not pass the variable on would be treated as outside, the stricter way round.

**What goes back to an AI that may not read** (`src/redact.rs`). It writes interface code that runs next to the notes,
and that code could log them or name a field after one. So for such an AI the page's errors are cut down to messages
the JavaScript engine words itself, places that exist in the interface's files, and names and Alpine expressions that
are already in those files; and `data_inspect_shape` lists no values and stands in for kind or field names the code
does not use. The result says when something was hidden. The error log is written to the home folder, not `ui/`, where a
command-line agent could read it unasked. When a built-in conversation moves from a model here to one that is not, the
results those tools gave in full are withheld from it.

What is not a guarantee: this stops note text being copied back, not an AI that sets out to smuggle it (which errors
happen, where, and how many items there are can all be made to carry it). A command-line agent also has file tools of
its own, and its permission settings, not this app, decide whether it may open `notes.db`.

## Links

The web views can't reach the network or navigate away, and that stays so. A web link is opened by the **core**,
in the system browser (`src/links.rs`):

* `bootstrap.js` catches a real click (or middle click) on any `<a href="http(s)://…">` an interface draws, and
  `notesApi.openLink(url)` does the same for what isn't an anchor. Both only call `link_open`.
* `link_open` puts up a **card** and opens nothing: a web view of its own (`link-card`, bundled
  `shell/link.html`) in the middle of the main window, showing the site and the whole address. Only **Open link**
  there hands the address to the browser. Cancel has the focus, Esc cancels, and Open link is enabled after 0.6 s.
  The card is made for each question (so it is above the panel too) and one is shown at a time.
* **Why it always asks:** an address is sent to the site, so code that could open one unasked could send note text
  anywhere, and the interface is AI-written and may run libraries. Don't add a way to skip the question that the
  page can influence. A check that the click was real, made in the page, is not one: page code can call the
  command itself.
* Only `http` and `https`, no user name or password in the address, at most 2000 characters. `link_pending` and
  `link_answer` are for the card alone (`capabilities/link-card.json` and a check of the caller).
* The default UI is plain text and draws no links; Markdown is left for the user to ask for (it is one of the
  *Ideas to Build*). Web links in the AI panel's replies are still not followed (the address is a tooltip); the one
  live kind is a link to a note, `note:<id>` (see *Opening a note from an answer*).

## Attached files

Pictures and any other file can be added to a note (`src/attachments.rs`, rows in `src/db/attachments.rs`).

* **Where.** `<home>/attachments/<sha256>`, one file per distinct content; the `attachments` table says which item
  each was added to, its name and type. 50 MB per file. Not in the database, so backups don't hold seven copies.
* **Interface API.** `notesApi.attach(itemId, file)` (the bytes are the raw IPC body), `attachments(itemId)`,
  `openAttachment(id)`. There is no remove. A note's text refers to a file as `![name](attachment:<id>)` or
  `[name](attachment:<id>)`; the default UI inserts those on paste and drop (it has no button for it).
* **Pictures in the editor** (`default-ui/core/note-text.js`): the default editor is a
  `contenteditable="plaintext-only"` box that draws each picture reference as the picture, not a `<textarea>`.
  The note's text is unchanged. Four things it has to do, each found by trying (`e2e/tests/editor.spec.ts`):
  make a **new** editable element on every redraw (undo in a reused one pasted one note's deleted text into the
  next), drop the one spare line break the box ends in, put multi-line pastes in itself (the web view wraps
  them in elements), and **put the scroll position back** when the same note is drawn again (a new element starts
  at the top, so pasting a picture halfway down a long note threw the page to the top; `draw(text, keepScroll)`).
  After a picture is attached `insertLine` (`attach.js`) scrolls it into view if it landed below the visible part.
  The scrollbar thumb has a minimum length (`core/base.css`), or a very long note shrinks it to a sliver.
* **Serving.** `ui://…/_attachments/<id>` (ranges supported), with `Content-Security-Policy: sandbox`, `nosniff` and
  no caching; HTML, XML and script are served as plain text. `allow_navigation` refuses it as a page. An answer is
  built in memory, so one to a `Range` request is cut to 4 MB (`MAX_RANGE_BYTES`; `bytes=0-` of a film gets the first
  4 MB as a 206 and the player asks again), and a HEAD reads nothing. A request without `Range` still gets the whole
  file, up to the 50 MB limit.
* **Adding** (`attachments::store`) hashes the bytes, and writes them (to a `.partial` file, then renames) only if no
  file of that name is there already; if one was removed between that look and the row being written, it writes then.
  `attachment_add` uses the IPC body where it arrived, with `block_in_place`, not a copy (`Request` only lends it, so
  `AppState::blocking` could not be used).
* **Opening one** goes through the link card (`links.rs`), because the interface can make a file itself and what
  opens it is outside the sandbox. Only kinds in `OPENABLE` are opened; anything else is shown in its folder. The
  copy handed over is in `<home>/opened/<id>/`, read-only and marked as from the internet (Windows). Don't open
  anything without the card.
* **Removal** (`drop_unused`) happens only after something is removed for good from the Trash, and only for a file
  whose item is in neither `items` nor `trash` and whose id appears in no item, Trash entry or earlier version.
* **Backups** give each file a second name in `backups/attachments/` (a hard link), kept while the notes or any of
  the seven database copies list it; `locate` falls back to it, so restoring an older `notes.db` needs nothing more.
* **Export** writes `files/` and `attachments.json`, and points the Markdown files at them.

## Layout

```
src-tauri/            Rust core
  src/applog.rs       the log file, and the message box for a start that failed
  src/db.rs           items table (+ JSON meta) and FTS5 search
  src/db/history.rs   the Trash and each note's earlier versions
  src/attachments.rs  files attached to notes: storing, serving, backing up, opening
  src/backup.rs       daily database backups, restoring one, and the export to JSON + Markdown files
  src/voice.rs        a speech-to-text model on this computer: settings, the three kinds, one recording at a time
  src/faster_whisper_helper.py   what voice.rs runs for the faster-whisper kind (written to <home>/voice/)
  src/speech.rs       a text-to-speech voice on this computer (read aloud): settings, the three kinds, voices, one text at a time
  src/kokoro_helper.py   what speech.rs runs for the kokoro kind, and what the user runs once to set Kokoro up (written to <home>/voice/)
  src/import.rs       bringing in an export, or Markdown and text files
  src/leaving.rs      lets the page save before the app closes or a screen takes its place
  src/protocol.rs     ui:// handler: path jail, no-cache, strict CSP header
  src/links.rs        web links (and attached files): the card that asks, then the browser or program
  src/bootstrap.js    injected before page scripts: window.notesApi, uiState,
                      error telemetry, revert/AI-panel shortcuts, AI-panel margin,
                      appStatus.onOpenNote (the panel's note links)
  src/reload.rs       debounced reloads, page-ready tracking, runtime errors (and <home>/runtime_errors.log)
  src/redact.rs       what an AI that may not read notes is shown of errors and data names
  src/watcher.rs      file watcher (auto-commits manual edits as "[manual] …")
  src/snapshot.rs     git2 commit / history / revert / restore / reset
  src/snapshot/pack.rs  writes the history's loose objects into one pack, now and then (libgit2 has no gc)
  src/snapshot/update.rs  at start, merges a newer default interface's changes into the user's (UPDATE.md for the rest)
  src/nudges.rs       housekeeping advice appended to UI write results
  src/mcp/            MCP tools + guidelines, local socket and HTTP transports
  src/ai/             provider settings, setup probes (probe.rs), built-in API agent (chat.rs)
  src/command_bar.rs  the docked AI panel (a second web view in the main window) + its agent commands
  src/panel_theme.rs  the interface's colours and font on the AI panel and the app's screens, readable ones only
  src/acp/            agent hub behind the AI panel + the ACP client for CLI agents
  src/onboarding.rs   the welcome/setup screen: navigation + the single gated `setup_call` command
  src/welcome_note.rs the overview note added when the first-run flow ends (text: welcome_note.txt)
  src/bin/malleable-notes-mcp.rs   stdio ↔ app bridge for MCP clients
default-ui/           seed UI embedded in the binary (extracted on first run)
shell/                immutable bundled pages (AI panel, welcome/setup screen, link card)
site/                 the website (Vite, TypeScript, anime.js); no part of the app
```

## A UI that stays easy for an AI to change

An agent starts every session knowing nothing about the code it wrote last time, so the seed UI
is organised to be quick to re-learn, and the app nudges agents to keep it that way:

```
index.html              thin shell: 3 slots (header, content, overlay) + one <script> line per feature
FEATURES.md             the map the agent maintains: features, files, slots, data fields, events
core/features.js        Features.register({ id, slot, css, html })
core/theme.css          design tokens: light, dark and reading (restyle here)
core/base.css           reset, slot layout, shared buttons
features/<name>/        one folder per feature: its script and its stylesheet
```

* **Status bar.** The seed UI has a slim bar along the bottom (`features/status/`, in the `footer` slot).
  It shows the AI's state (a dot plus "Claude Code · ready / working… / error", or "No AI connected";
  click it to open the AI panel), the last change an AI made to the UI with an **Undo** link, and the
  note count. It reads `window.appStatus`, a read-only SDK the core injects next to `notesApi`; it exposes
  only the AI's display name and state, the app's name, and (`appStatus.usage()`) the app's sizes and
  counts, never an address, path or key.
* **App size and usage.** **Help, App Size and Usage** opens a screen with how much memory and processor
  the app is using (the app, its web views and the AI helper program) and how much space it takes on disk
  (interface files and their history, the notes database, backups, exports, the web view's cache, the
  program files). It measures again every 2 seconds while open, and Refresh measures the disk again.
  Memory is read on Windows only; sizes are of the files themselves, so they read lower than Explorer's
  "Size on disk".
* **Keyboard shortcuts.** **Help, Keyboard Shortcuts** opens a small dialog over the page you are on (Esc or
  Close puts it away) listing the shortcuts: the AI panel, undo and reload (as set under `[hotkeys]` in
  `config.toml`), new note, the AI panel's own keys and, on Windows, the menu keys. The core fills the list
  in (`src/dialogs.rs`, which does About too) and runs `src-tauri/src/dialog.js` in the page, so it also works
  from the native menu and over the setup screens or a broken interface.
* **Local Models.** **AI, Local Models** (`ai.local_models`, `Step::LocalModels`, `localModelsView` in
  `shell/onboarding.js`) is three parts on one screen. *Language model: Ollama* walks through running a model on your own
  computer: install, start, download a model (commands to copy), then pick one and use it, with where each step stands
  now. Models that run on Ollama's own servers (names ending in `cloud`) are left out of its list. The suggested models
  are `OLLAMA_SUGGESTIONS` in `shell/onboarding.js`. *Voice: speech to text* adds a Whisper that runs on this computer
  (see *Speech to text*, below), and *Voice: reading aloud* a text-to-speech voice, Kokoro for one, that the user
  chooses by listening (see *Reading aloud*, below). On a wide page (`.page.wide`, `.columns.even.sections`) the
  language model stands on the left and the two voice parts, the audio models, on the right (`.aside`); one column, in
  that order, when narrow. The voice parts' tiles stay one to a row there (`.columns.even .add-grid`).
* **Ideas to build.** **Help, Ideas to Build** opens a list of things the app could become (Markdown with
  or without a preview, a tier list, a snapshot time machine, a spaced-repetition deck, media in notes, a
  decision matrix, a whiteboard, reminders and a focus timer, an archive, a Kanban board, checklists, links
  between notes, tags and folders, pinned notes and a home screen, a calendar, a quick switcher, templates, your
  own kinds of note, a writing mode, charts, dictation with your own Whisper, read aloud in a voice you choose). Each is a change to the interface, so each can be asked of the AI or
  built by hand. The default UI has no archive; the core still keeps each item's
  `archived` flag, and the default UI lists and searches archived items like any other. Nor does it pin: the core
  keeps `pinned` too, and the default UI lists notes by date alone.
  Each idea carries a ready-made **prompt**, shown under it with two words: **Copy prompt** (to the clipboard, to paste
  into the AI panel) and **Use in AI panel** (`finish(true, prompt)`: the panel opens with the prompt in its text box,
  not sent, as the welcome page's examples do; like those it also ends the first-run flow if that was not finished).
  The list is the `IDEAS` array in `shell/onboarding.js`, entries of `[title, what it is, prompt]`; add an entry to add an
  idea (`window.spec.ts` counts them). A prompt asks only for what the notes page can do (note fields, attached files,
  reminders), never for what only the core can reach: a page cannot read a note's history or the interface's versions, so
  the time machine asks for snapshots the feature keeps in the note's own fields, though its description speaks of
  Git snapshots. Keep the small buttons `.btn.small` and never `.btn.primary`: `screens-theme.spec.ts` looks for
  the one primary button on the page.
* **Libraries.** **UI → Libraries** adds a code library from npm (three.js, Chart.js) for the AI to use.
  You type the package name and are shown who publishes it, how much it is used, when it was released
  and any known security problem before adding it. The version stays as added; **Check for updates**
  says when a newer one exists or yours has a known problem, and **Update…** shows the new one before
  changing to it. Adding, updating and removing are each a version you can undo. Files go in
  `ui/vendor/<name>/`, and `vendor/LIBRARIES.md` tells the AI how to load them. The screen also flags a
  library whose files have changed, and lists anything else in `vendor/`. Only libraries with a file
  that runs in a browser as it comes can be added: no build step, and no other packages to fetch.
* **Which default it started from.** `ui/.default-ui.json` holds the release and a SHA-256 of the files of the
  default the interface was written out from (first run, reset; `paths.rs`). It is part of every version, so undo
  and restore carry it with the files it describes, and the dot keeps it from the AI's file tools. The update at
  start reads it (*Updating an interface the AI has changed*, below). No file means the interface is from before
  0.1.0 was released.
* **Map file.** Agents are told (server instructions, guidelines and the first prompt) to read
  `FEATURES.md` first and update it with every change.
* **Housekeeping nudges.** Every `ui_write_file` / `ui_write_files` / `ui_patch_file` / `ui_delete_file` result may end with
  a "Housekeeping (not errors…)" block: a file over 300 lines, `index.html` over 60 lines, feature code
  outside `features/<name>/`, a feature missing from `FEATURES.md`, or a map entry for a feature that no
  longer exists; layout that hides the status bar (a solid full-window `position: fixed` box, `100vh` /
  `100vw`); a restyle that leaves out a theme (see above); and a page that reads aloud or listens with the browser's own
  engines (`speechSynthesis`, `SpeechRecognition`) instead of the models the user attached (see *Reading aloud*, below).
  Advice only; nothing is rejected. Thresholds are constants in `src/nudges.rs`.
* **UI → Tidy Up UI** puts a "restructure without changing behaviour" request in the AI panel for
  you to review and send. On an older UI it first installs `core/features.js` (as its own undoable
  commit) so the request can rely on it. Run it after many changes to keep the files tidy.

## Updating an interface the AI has changed

The default interface is copied into `ui/` once, so on its own a fix to `default-ui/` would reach only new and reset
interfaces. At every start, `Snapshots::update_default` (`src/snapshot/update.rs`, called in `lib.rs` before the
watcher starts and the window is made) compares the stamp in `ui/.default-ui.json` with this build's default
(`paths::DefaultUi`). When they differ it brings the change in as **one version** (`[update] …`, "App update" on the
All changes screen), so one undo takes it back.

* **A three-way merge, file by file.** The base is the default the interface started from: `refs/defaults/<fingerprint>`
  (kept by an earlier update), or else the oldest version whose stamp names that fingerprint *and* whose files hash to
  it (the first version, a reset), so a version the AI changed is never taken for the default. An interface with no
  stamp (from before 0.1.0) uses its newest reset or its first version, unchecked; a wrong base makes the merge keep
  more of the interface, not less. Then, for each file of the old or the new default:
  * the default didn't change it, or the interface already has the new text: left alone;
  * the interface has it as it came: it takes the new default's version (a new file is added);
  * both changed it: `git2::merge_file`, written if the two changes don't touch;
  * a file the default removed goes only if the interface has it as it came and no file that stays names it;
  * anything else (a clash, a file the AI deleted or renamed, a new default file whose name the AI already used, a
    removed file still named somewhere) is left as it is and described, with the default's change as a diff, in
    `ui/UPDATE.md`. An earlier update's notes stay below the new ones.
  Line endings don't count as changes (the embedded default has CRLF where git checked it out that way), and each
  file written keeps the line endings it had.
* **Then** the AI panel opens with a request to read `UPDATE.md`, bring each change in and delete the file, in its
  box and not sent (`Updated::prompt`, like Tidy Up), unless a setup screen is showing. When everything fitted,
  nothing is said. `guidelines.md` ("Files and tools") tells the AI what the file is and not to act on it unasked.
* **Once.** The new default is kept untouched as a commit under `refs/defaults/<fingerprint>` (not listed among the
  versions). That reference means the update was made, so an update the user undid, or left behind by restoring an
  older version, is not made again at the next start. A build of an older release than the stamp's leaves the
  interface alone; two builds of one release (development) do update. Edits made while the app was closed are saved
  first, as `[auto] snapshot before update`. If a write or the commit fails, every file is put back.
* **Without a base** (a history made again by hand) nothing is brought in: the stamp moves on, the version says so,
  and the next update starts from this build's default.
* **What it can't do.** A merge that is clean as text can still be wrong as code (git has the same limit): the reload
  reports the page's errors, and the update is one undo. A default file the AI moved is reported as gone, not
  followed. So prefer a fix in the core (`bootstrap.js`, a Rust command) when the behaviour is not the interface's own
  choice: that reaches everyone with no merge at all.
* **Your own interface** (`~/.malleable-notes/ui`) gets a `default-ui/` change the same way, at the first start of a
  rebuilt app, as one version you can undo. Nothing needs copying by hand any more.
* **Tested** in `snapshot/update.rs` (each case above) and `e2e/tests/default-update.spec.ts` (an earlier default made
  from this build's, with its history, before the app starts: what fits is merged, the panel opens with the request,
  and an update that was undone stays undone across a restart). **Not tried:** a real release-to-release update of an
  interface a real AI built.

## Run

Requirements: Rust 1.90+, plus WebView2 on Windows (already installed on Windows 11). macOS needs
version 14 or newer.

```sh
cargo build                      # builds the app and the MCP bridge
cargo run -p malleable-notes     # or: target/debug/malleable-notes(.exe)
cargo test                       # unit + MCP + built-in agent integration tests
```

Data lives in `~/.malleable-notes/`. Set `MALLEABLE_NOTES_HOME` to use another
folder (handy for experiments).

### Building an installer

```sh
cargo install tauri-cli --version "^2" --locked   # once
cargo tauri build                                  # installers land in target/release/bundle/
```

The Tauri CLI bundles every `[[bin]]` of the package, so the installer puts
`malleable-notes-mcp.exe` (the stdio bridge, see below) next to the app, which is where the app
looks for it. The seed UI and the bundled pages are compiled into the executable, so the
installed app needs no other files (only WebView2, which the installer downloads if it is missing).

**Releasing.** The version is in `src-tauri/Cargo.toml` alone (`tauri.conf.json` takes it from there); the About
screen, `app.log`, the installer's name and the MCP server show it. Add a section to `RELEASE_NOTES.md`, then
`cargo tauri build --bundles nsis`: one installer, for the current user, no administrator needed. Ship what the
Tauri CLI builds (its programs need no Visual C++ runtime, checked on 0.1.0). It is not signed, so Windows warns.
Install and try it before uploading it. The installer has no licence page on purpose: Tauri's NSIS page can only say "I Agree",
and the GPL needs no acceptance to run a program (section 9). Showing one with a plain "Next" would need our own copy of the
bundler's `installer.nsi` (`bundle.windows.nsis.template`). `docs/screenshot.png` is the picture in the README.
The release profile (`Cargo.toml`) is `lto = "thin"`, `codegen-units = 1`, `strip = true`; **never `panic = "abort"`**: the
database and snapshot code take back a lock that a panic poisoned (`unwrap_or_else(|e| e.into_inner())`), which needs
unwinding. With the default profile the exe was 36 MB and the installer 11 MB; with this one they are 33.7 MB and 9.1 MB
(28 December 2026, a little more code than before), and a release build takes about 6 minutes.
**Attach the installer to the GitHub release as `Malleable-Notes-setup.exe`**, exactly that name, and don't mark it a
pre-release: the website's Download buttons lead to `releases/latest/download/` and that name (`DOWNLOAD_URL` in
`site/src/content.ts`). The site then needs no change for a new version.

**The website** is `site/` (`npm ci`, then `npm run dev` or `npm run build` there). `.github/workflows/site.yml` builds it and
publishes it on GitHub Pages at each push to `main` that changes it, or by hand from the Actions tab. It needs *Settings,
Pages, Source: GitHub Actions*, and it stops before publishing if the installer can't be downloaded. The site's address comes
from the Pages settings, so a custom domain set there needs only a new run; search engine codes are repository variables (`site/.env.example`).
Its words are in `site/src/content.ts` alone: keep them in step with the app.

## Your notes are safe

The core, not the AI-written UI, keeps your notes safe, so no rewrite of the interface can touch
these:

- **Saving before leaving** (`src/leaving.rs`). A reload delivers what a page sends from `pagehide`; closing the
  window (Alt+F4, the title bar's X, Quit) and one of the app's screens taking the page's place do not. For those the
  core dispatches a `pagehide` itself first and waits (150 ms before a screen; 1200 ms before closing, so an
  interface's own 400 ms timer fires too even when a hidden page's timers are held to one a second, then for a write
  under way). **On closing the window is hidden at once** (right after the `pagehide` is sent), so the wait and the web
  views' shutdown happen out of sight and the close button feels instant (it was 0.6 to 1 s of a frozen window). A second
  launch during that wait reaches this copy through the single-instance plugin, and `leaving::cancel` keeps the app
  open: the window comes back and the page is reloaded (it had been told it was going). The default UI saves after a 400 ms pause, at
  least every 2 s and on `pagehide`, and keeps a note open while it can't be saved (`features/notes/save.js`).
  Shutting Windows down or logging off is not covered.
- **Daily backup.** At startup, and then every 5 minutes while the app is open, the core makes sure today's
  copy of the database exists in `<data folder>/backups/notes-YYYY-MM-DD.db` and keeps the newest 7. **Today's copy
  is made again when the notes changed after it** (`backup::refresh_if_changed`): it is looked at every 5 minutes and
  replaced if it is at least 10 minutes old and no longer matches the notes (`Db::summary`: how many notes, when the
  newest changed, how many are in the Trash; read from the copy with `Db::summary_of_copy`, so it also holds across a
  restart). So it is at most about 15 minutes behind, not a day. Only today's file is ever replaced, by a whole new
  copy (written as `.partial`, then renamed over it), so earlier days keep what they had and a copy that fails leaves
  the old one; the copy holds the Trash and the note history, so what was deleted or overwritten since is in it.
  Where the file is open (Windows: the Restore screen is reading it) the rename fails, the old copy stays and the next
  look tries again. A database with no notes is never backed up, so an empty copy cannot push out good ones. The
  copy is made with SQLite's `VACUUM INTO` on a read-only connection of its own, so it is
  consistent while the app is running and never holds up saving or searching notes. The attached files' second names
  (`attachments::back_up`) are made after each new copy, and otherwise once an hour.
  **By hand** (the app has a screen for it, next): quit the app, delete `notes.db` (and `notes.db-wal` /
  `notes.db-shm` if present) in the data folder, and copy the backup there as `notes.db`.
- **File → Restore a Backup** (`src/backup.rs`, `src/db/restore.rs`) lists the daily copies with what each would
  change, and restores one on a second click. It replaces the whole database (notes, Trash, history, the list of
  attached files) by copying pages into the open connection with SQLite's backup API: no file swap, no stray
  write-ahead log, all or nothing, and older copies get the newer tables. The notes as they were are first written to
  `backups/before-restore-<time>.db` (newest 10, listed on the same screen, so a restore can be undone). Past
  reminders are marked as announced. Only the setup page can list or restore (`backups`, `backup_restore`), by a file
  name that must be one of those two kinds.
- **A damaged `notes.db`** (SQLite says "not a database" or "corrupt" at open, and only then) would stop the app from
  starting, so it is moved to `backups/damaged-<time>.db` with its `-wal`, an empty one is started and the app opens
  on the restore screen, saying so (`backup::open_notes`). It is never listed as a backup.
- **File → Export Notes** opens a screen (so the notes page, which can run the menu item, can't have copies made
  one after another); its **Export my notes** button writes `<data folder>/exports/notes-<date-time>/`, with a link to
  open it: `items.json`
  (every item of every kind, archived or not, with all fields, so nothing is lost) and
  `markdown/`, one `.md` file per item with a small header (id, kind, dates, pinned, archived, extra
  fields) followed by the title and body, so any editor can open them. Each export gets its own
  folder.
- **File → Import Notes** (`src/import.rs`, `src/db/import.rs`) takes an export (a folder with `items.json` and
  `markdown/`, or its `items.json`), lossless, or `.md`, `.markdown` and `.txt` files (folders inside included; hidden
  ones, links and other exports are not entered; at most 5000). **It only adds.** The same note is left alone, so
  importing twice adds once; an exported note whose id now holds something else goes in beside it. Past reminders are
  marked as announced. The screen shows what was found, and nothing is added until its button. Pictures linked from
  loose Markdown files are not brought in. The core opens the system dialog (`rfd`, not Tauri's dialog plugin, which
  replaces `alert` and `confirm` in the page), so no page names a path; debug builds take it from
  `MALLEABLE_NOTES_IMPORT_FROM` instead, for the end-to-end tests. An export may be someone else's: its attached
  files are taken only from inside its own `files/`, so it can't have the app read `secrets.toml` into a note.
- **Start Over** with *Erase my notes* also deletes the backups (the whole folder, so the copies made by
  restoring and any damaged file too), because copies must not outlive
  the notes you asked to erase. It empties the Trash and the note history too. Exports you made yourself
  stay where they are.
- **Trash** (`src/db/history.rs`). `notesApi.remove` moves the item from `items` to a `trash` table, so nothing
  that reads `items` (search, the AI's note tools, reminders, export) has to know about it. A blank note with no
  history is simply removed. **File → Trash** restores (under a new id if the old one was taken again), deletes
  one forever, or empties it. Nothing is purged by age.
- **Note history** (same file). Before an update changes `title`, `body` or `meta`, the old state is copied to
  `item_versions` if the change removes text (100 bytes, or 10 bytes that are half of it) or drops a `meta` field,
  or if the newest copy (or the note itself, with none yet) is at least 5 minutes old. Per note: 30 copies a day
  (so a save in a loop can't push out earlier days), 200 in all, 20 MB (whatever their size, the newest 5 stay, and
  the first copy of each of the last 7 days that have one).
  **File → Note History** or `notesApi.showHistory(id)` (the default UI's **History** button) shows them;
  restoring takes a second click and keeps the current state as a copy first. The export holds neither the Trash nor the history; the
  daily backups hold both.
- **Only the setup page** can read, restore or erase either (`setup_call`); the interface can open the screens
  and nothing more. This guards against a UI's bugs: code that set out to destroy a note could still wear its
  history down in small steps, and a command-line agent with its own file tools can reach `notes.db`.

## Speed with many notes

Things that are proportional to the amount of text, and what keeps them off the hot path:

* **Lists and searches can return the start of each text.** `notesApi.list({ body_chars: 400 })` and
  `notesApi.search(q, { body_chars: 400, include_archived: true })` cut each `body` to that many characters in SQL
  (`db::item_cols`, one character more is read to tell a cut from a fit) and mark the item `body_truncated`.
  Without `body_chars` nothing changes, so interfaces that were written before it still get whole texts. The default
  UI asks for 400 and reads a note whole with `get` when it is opened (`PREVIEW_CHARS`, `select` in `notes.js`): loading
  every body, 100 MB of JSON for 5,000 notes of 20 KB, happened at every page load, and a reload follows every AI write.
  **A cut item must not be saved back**: `check` refuses an upsert that has `body_truncated` and a `body` (a whole item
  is passed back unchanged by some pages), and says to use `get`. `guidelines.md` ("Long lists") tells the AI.
* **Reads don't wait for writes** (`Db::read`, `db.rs`). Every read and every write used to go through one
  `Mutex<Connection>`, so a save, an import or the first read after a restore held up the page's list, the AI's note
  tools and the reminder check. Reads that change nothing (`list`, `get`, `search_with`, `count`, `inspect_shape`,
  `attachment`, `attachments_of`, the three note tools, the reminder check) now use a pool of read-only connections,
  up to 4 kept idle and more opened when more reads overlap. The notes are in write-ahead mode, where a reader never
  waits for the writer and sees what was committed when it began, so a read that starts after `upsert` returned finds
  the note (a test does this 30 times in a row). Writes, and anything that needs one view of both (history, Trash, import
  planning), stay on `conn`; backups and the Restore screen's comparison keep opening a connection of their own
  (`Db::reader`), because they attach a database or read for long. An in-memory database (the unit tests) has no file to
  open a second time, so it reads through `conn`, as does a file database whose second connection can't be opened.
  `restore_from` empties the pool. A test holds `conn` and does every read from another thread.
* **The reminder check reads an index, not the notes.** It runs every 5 seconds (through a pooled read connection,
  so a save never waits for it and it never waits for a save), and `meta` is stored after `body`, so `instr(meta, '"remind_at"')` read every note's whole text (about 50 ms for 5,000
  notes of 20 KB). `idx_items_remind` (`db/reminders.rs`) is a partial index on `meta.remind_at`, made by `Db::prepare`
  (so for an existing database at its next start, and again after a restore). The query has to say the index's own
  expression for SQLite to use it; a test reads the query plan. `json_valid` guards it, so a `meta` that is not JSON
  (a hand-edited database) can't make a write fail.
* **The default UI does little per keystroke** (`default-ui/features/notes/notes.js`). Alpine does not keep the result
  of a getter, so `visibleNotes` used to copy and `localeCompare`-sort every note at every access (several times
  for each redraw, at every save); now `notes` is held newest first (`load` sorts once, with a plain string compare of
  the ISO times; `createNote` and `replace` keep it in order) and the getter only picks the list. `replace` also keeps just
  the start of the text, like every other row. The word count is a data property (`words`) made by `countSoon` at most
  every 300 ms, with a loop that allocates nothing (`countWords`: the same count as `split(/\s+/)`), where a getter
  split the whole text at every key. The status event's watch is on `notes.length`: a `$watch` on an object reads all of
  it (Alpine runs `JSON.stringify` over it), so `$watch('notes')` read every note at every save.
* **The interface history is packed** (`snapshot/pack.rs`). libgit2 writes each object as a file and has no `gc`; a
  version adds about 35, so a used history was thousands of small files (each a disk cluster, each scanned by
  antivirus). A thread looks every 10 minutes (the first look 45 s after the start) and, when at least 300 objects are
  loose and at least a quarter as many as the pack holds, writes everything the history has, reachable or not, into one
  pack (taking the history's lock) and only then removes the loose files and the packs it replaces. It never deletes
  an object. The result is an ordinary Git history. Windows keeps the object files read-only, so `make_writable` comes first.
  Each commit still stages the whole folder (`add_all`, then `update_all`). That is probably a walk and not a read of every
  file (libgit2 should go by file times and sizes), but it was not measured: time it if `vendor/` grows large.

## Reminders and desktop notifications

An interface asks for a reminder by storing a time in an item's `meta.remind_at` (ISO-8601, or the value
of a `datetime-local` input) with `notesApi.upsert`; there is no other API. The core
(`src-tauri/src/reminders.rs`) looks every 5 seconds and shows a desktop notification with the item's
title and the start of its text. The default interface has no reminder controls: ask the AI to add them.

- Each time is announced once. A new time is announced again; removing the field or archiving the item
  cancels it. The core records what it announced in its own table and never edits the item.
- Nothing is sent while the app is closed. What came due meanwhile is announced after the next start,
  as one notification if there are more than three.
- Since the interface is AI-written, notifications are short plain text and at most 6 a minute.
  `notifications = false` in `config.toml` turns them off (restart afterwards), as does the app's entry
  under Windows Settings, Notifications.
- Clicking a notification does not open the item.
- On Windows the app registers its name and icon under
  `HKCU\Software\Classes\AppUserModelId\<identifier>`, so notifications carry the name you gave the app,
  also in a build that was never installed.

## Speech to text (a Whisper on this computer)

**AI → Local Models**, under *Voice: speech to text*, registers a speech-to-text model that runs on this computer, so
that an interface can offer dictation without the browser's own speech recognition (which sends sound to an online
service). It is **speech to text only**: Whisper cannot speak. Reading aloud is a different kind of model, with a
part of its own (*Reading aloud*, below). The core offers the capability and the default UI has no microphone button: the AI builds one
when asked (*Help → Ideas to Build → Dictation, with your own Whisper*), following the "Speech to text" section of
`guidelines.md`.

* **Three kinds** (`[voice]` in `config.toml`, `VoiceConfig` in `config.rs`, none until one is saved; `voice.rs` does the
  work):
  * `faster-whisper`: the Python package. The app writes `src/faster_whisper_helper.py` to `<home>/voice/` and runs it
    with the user's Python (found by `detect`, which tries `python`, `py` and `python3` with arguments, because the
    Microsoft Store's `python.exe` stub only opens the Store when run without any). The model is chosen from a list
    (`MODELS` in `shell/voice-connect.js`).
    **The app never downloads a model.** The helper runs with `HF_HUB_OFFLINE=1`; a model that is not on the computer exits
    with status 2 and the screen shows the one command to run once in a terminal (`download_command`, which `print`s the
    folder at the end: `medium` is 1.5 GB, took about 9 minutes here, and shows nothing while it works, so without the
    print the user could not tell it had finished; File Explorer also shows the new file as 0 KB for a while).
    **The card.** `WhisperModel(device="auto")` uses an NVIDIA card whenever ctranslate2 sees one, and a missing CUDA
    library (`cublas64_12.dll is not found`) only fails once the model runs, as the result is read. The helper therefore
    runs the whole job on `auto`, and if that raises while a card is present, again on the processor (`cpu`, `int8`);
    with both failing it says both reasons. Cost: a computer in that state loads the model twice per recording.
  * `server`: an OpenAI-style `POST <address>/v1/audio/transcriptions` (speaches, faster-whisper-server, LocalAI…), with a
    multipart body built by hand.
  * `command`: any program; `{file}` in its arguments is the recording (added as the last argument if absent), the text is
    what it prints on stdout.
* **Saved only if it works.** The screen tries what was chosen on a second of silence (`voice_test`) and saves it
  (`voice_save`) only if that worked, as connecting an AI does. *Test again* and *Remove* (twice-click) are on the "In
  use" panel. Start Over forgets the voice model with the saved AI connections (`start_over`'s `forget_ai`).
* **Who may choose.** Only the setup page: `voice_get`, `voice_detect`, `voice_test`, `voice_save` and `voice_remove` are
  `setup_call` operations and not in `PANEL_OPS` (a unit test lists them). The model, program, arguments and address
  come from there and from nowhere else; `clean` checks each (no control characters, a language of 2 or 3 letters, an
  address with no user name or password) and is also run on what `config.toml` holds at startup, so a hand-edited
  value that would not have been accepted is ignored. A server has to be on this computer (`probe::is_local`), so
  that what the user said stays there. A model name is shown inside a copyable download command only if it is made of
  letters, digits and `. - _ /` (`is_model_name`); otherwise the screen says it is not a folder holding a model.
* **What the notes page gets.** `notesApi.transcribe(wavBlob)` (`bootstrap.js`; `voice_transcribe` in `commands.rs`, listed
  in `capabilities/main.json`) takes the recording as the raw IPC body and returns the text or throws a sentence. It
  chooses nothing: no model, program, address or option travels with it. `appStatus.get().voice` is `{ label }` or
  `null` (the label, such as "Whisper server · small", never an address, path or argument).
* **Limits** (`voice.rs`): a WAV of up to 25 MB (`MAX_AUDIO_BYTES`, 16 kHz mono 16-bit is what the guidelines ask for);
  one recording at a time, process-wide (a second waits its turn: a Whisper model can fill the memory); 5 minutes for a
  program, then it is killed. The recording is written to `<home>/voice/tmp/`, deleted when the work is done whatever its
  result, and anything older than an hour there is swept at the next use (a crash). The program runs without a console
  window (`CREATE_NO_WINDOW`) and with `NoDefaultCurrentDirectoryInExePath=1`, like the agents.
* **Cost.** A `faster-whisper` or `command` model is started again for every recording, so a dictation takes a few seconds
  more than the speaking does while the model loads. A long-lived worker would remove that; a Whisper *server* has no such
  cost and is the better choice for frequent use.
* **Tested.** `voice.rs` and `ai/mod.rs` unit tests (a fake server, fake programs, the one-at-a-time gate);
  `e2e/tests/voice.spec.ts` (a mock server and a stand-in program end to end through the screen and `notesApi`, a refusal,
  a non-local address, the setup-only gate, and a recording from Chromium's fake microphone turned into a WAV the way
  the guidelines describe), and, where the computer has a downloaded Whisper model, the real faster-whisper through the screen
  (the smallest one it has; skipped otherwise). Run by hand on the development machine: `medium` read back a sentence
  spoken by Windows' own voice word for word, on the processor after the card failed (about 10 s a recording).
  A unit test runs the helper against stand-in modules to keep the card fallback. **Not tried:** a real microphone: the
  e2e uses `--use-fake-ui-for-media-stream`, which skips the permission question WebView2 would put to the user
  (`App.launch({ browserArgs })`).

## Reading aloud (a voice on this computer)

**AI → Local Models**, under *Voice: reading aloud*, registers a text-to-speech voice that runs on this computer, so that
an interface can read a note aloud in a voice the user picked, instead of the browser's `speechSynthesis` (the robotic
default voice). It is the other half of *Speech to text* and has the same shape (`speech.rs` next to `voice.rs`, `speech_*`
setup operations next to `voice_*`). The core offers the capability and the default UI has no Read aloud button: the AI builds
one when asked (*Help → Ideas to Build → Read aloud, in a voice you choose*), following the "Reading aloud" section of
`guidelines.md`.

* **Three kinds** (`[speech]` in `config.toml`, `SpeechConfig` in `config.rs`, none until one is saved):
  * `kokoro`: the kokoro-onnx package with Kokoro-82M (Apache 2.0 code, 54 voices in the file, 41 of them offered: Japanese
    and Mandarin need packages the app doesn't ask for). `src/kokoro_helper.py` is written to `<home>/voice/` and run with
    the Python that has the package: `detect` looks first at the private environment (`<home>/voice/kokoro-env/`), then at
    `python`, `py` and `python3`. The model files are in `<home>/voice/kokoro/` (`kokoro-v1.0.onnx`, 326 MB, the best sound;
    `kokoro-v1.0.int8.onnx`, 92 MB; and `voices-v1.0.bin`, 28 MB), from the kokoro-onnx GitHub release.
    **The app never installs or downloads anything.** The screen shows one command to run once in a terminal,
    `python "<home>\voice\kokoro_helper.py" install`, which makes the private environment (so the user's own Python
    keeps its packages: kokoro-onnx wants numpy 2, which would have replaced the numpy 1.25 on the development machine),
    installs kokoro-onnx into it with pip, then downloads the model and voices, showing its progress (`download` does only
    the last part, for another model). Every file it fetches is checked against a SHA-256 written in the helper and kept
    only if it matches; the helper is the only place the sizes, checksums and the model list live (`check` reports them,
    and the screen is built from that). `MALLEABLE_KOKORO_RELEASE` replaces the download address (for tests only).
  * `server`: an OpenAI-style `POST <address>/v1/audio/speech` with `{ model, input, voice, response_format: "wav", speed }`
    (speaches, Kokoro-FastAPI, LocalAI…); the answer has to be a WAV file. The server's voices are listed from
    `GET /v1/audio/voices` where it has one.
  * `command`: any program (Piper, say). The text is on its standard input, and also in a file where an argument says
    `{file}`; `{output}` is where it writes the WAV file, and without that it prints the sound. A program has the one
    voice its arguments chose, so there is nothing to pick. The text goes to the program as input or a file, never
    as an argument, so a page can't put an option in front of a program with it.
* **A voice is chosen by listening.** The screen groups Kokoro's voices by language (the first letter of a name: `af_heart`
  is American English, female, called Heart) and has **Hear this voice**, which makes a short sentence in the voice
  (in its own language: `sample_for`) and plays it in the setup page. Playing is `AudioContext.decodeAudioData`
  on the WAV bytes the core sent as Base64, because the setup page's CSP has no `media-src`. **Use Kokoro** tries the
  voice the same way and saves it only if it worked (`speech_test`, `speech_save`; *Hear it* and *Remove* are on the "In use" panel).
* **Who may choose.** Only the setup page: `speech_get`, `speech_detect`, `speech_test`, `speech_save`, `speech_remove` and
  `speech_voices` are `setup_call` operations and not in `PANEL_OPS`. `clean` checks each value (a model file name, a voice
  of letters, digits and `. _ - : /`, an address without a user name, no control characters) and is run on what
  `config.toml` holds at startup. A server has to be on this computer (`probe::is_local`): what is read is the user's notes.
  Start Over forgets the voice with the saved AI connections.
* **What the notes page gets.** `notesApi.speak(text, { voice, speed })` (`bootstrap.js`; `speech_speak` in `commands.rs`,
  which answers with the raw WAV bytes, `tauri::ipc::Response`) resolves to a WAV `Blob`; the page plays it with
  `new Audio(URL.createObjectURL(blob))` (the notes page's CSP has `media-src ... blob:`). `notesApi.speechVoices()`
  lists the model's voices (empty for a program). `appStatus.get().speech` is `{ label, voice }` or `null`. The page chooses
  no model, program or address. It may name one of the model's voices (checked as a name, and by the helper against the
  voices file) and a speed (held to 0.5 to 2), which is how an AI-built voice picker works: the saved voice is the default.
* **How the AI is told to use it.** The first version relied on the "Reading aloud" section of `guidelines.md` alone, and an
  AI asked for a Read aloud button built it on `speechSynthesis` anyway (found on the development machine, with Kokoro
  attached). Why: Claude Code cuts an MCP server's instructions at about 2,048 characters (reported by users, not in
  Anthropic's docs), `guidelines.md` is 27,000 and the section was at about 16,000, so the AI never saw it. (It is also why
  the layout and theme rules are repeated in `PREAMBLE`.) So four things that don't depend on the AI reading the document:
  1. **`PREAMBLE`** (`acp/mod.rs`, command-line agents) and **`SYSTEM_INTRO`** (`ai/chat.rs`, the built-in agent) say it in
     one sentence: use the attached models, never the browser's, look at `speech_models`, read the section, check `appStatus` in the page.
  2. **The first paragraph of `guidelines.md`** (inside the first 2,000 characters) says it too.
  3. **`data_inspect_shape` has `speech_models`** (`read_aloud`, `speech_to_text`: what to call each, or null): what is
     attached right now, never an address or path (`nudges::Attached::of`).
  4. **A write-time nudge** (`nudges::speech_nudges`): a file that uses `speechSynthesis.speak(` or
     `new SpeechSynthesisUtterance(` without `notesApi.speak(`, or `new (webkit)SpeechRecognition(` without
     `notesApi.transcribe(`, gets a nudge in the write result that says what is attached at that moment (or that nothing
     is yet) and what to call. Comments that only name the API don't trigger it.
  The page itself also checks `appStatus.get().speech` when it loads, so the button follows the user adding or removing a
  voice without the AI being asked again. Tested in `nudges.rs` and `tests/mcp_tools.rs`. **Not tested:** whether a real
  Claude Code, Gemini or Ollama model now builds the button on `notesApi.speak` the first time: that depends on the model.
* **Limits** (`speech.rs`): 5,000 characters a call (`MAX_TEXT_CHARS`: about five minutes of speech, which takes a
  processor with no graphics card about a minute and a half), 60 MB of sound back, one text at a time process-wide (a
  second is refused at once with "still being read"; the guidelines tell a page to send pieces and wait for each),
  5 minutes for a program, then it is killed. Text and sound are written only for a program that asked for a file, in
  `<home>/voice/tmp/` and deleted when the work is done whatever its result; anything older than an hour is swept at the next use.
* **Cost.** Kokoro loads for every call (about 1.3 s) and then speaks at about a third of real time on a processor
  (8 s of speech in 2.6 s). A long note is read in pieces, a paragraph at a time with the first one short, and the page
  asks for the next piece while the current one plays. A long-lived worker, or a speech *server*, would remove the load;
  not built.
* **Tested.** `speech.rs`, `config.rs` and `ai/mod.rs` unit tests (a fake server, stand-in programs, the helper run for real
  against a stand-in `kokoro_onnx` module, a download that is not the expected file); `e2e/tests/speech.spec.ts` (a mock
  server and a stand-in program end to end through the screen and `notesApi`, playing what `speak` gives in the page, a refusal,
  a server that answers with an mp3, a non-local address, the setup-only gate, one text at a time, and the real Kokoro, linked
  into the test's folder from the real app folder, skipped where there is none). Run by hand: the helper's own `install` (a
  private environment, kokoro-onnx 0.6.1, both model files checked), and speech from several voices read back by
  faster-whisper word for word. **Not tried:** an actual loudspeaker (the tests check what was handed to the audio engine and
  that `play()` resolved, not what came out), and macOS or Linux.

## Connect an external agent (MCP)

The **AI** menu copies ready-made snippets. You can also set it up by hand:

```sh
# Claude Code (stdio bridge; starts the app if it isn't running)
claude mcp add malleable-notes -- "<path>/malleable-notes-mcp.exe"
```

```json
// Claude Desktop / Cursor / Gemini CLI
{ "mcpServers": { "malleable-notes": { "command": "<path>/malleable-notes-mcp.exe" } } }
```

Streamable HTTP is also served at `http://127.0.0.1:39217/mcp`. It requires
`Authorization: Bearer <token>`, with the token stored in `~/.malleable-notes/mcp-token`.
**AI → HTTP Endpoint and Token** shows the address and copies it with the token. It is a screen,
not a one-click copy, because on Windows the menu is part of the page and the AI-written UI could
otherwise put the token on the clipboard without you.

Tools: `ui_list_files`, `ui_read_file`, `ui_write_file`, `ui_write_files`, `ui_patch_file`,
`ui_delete_file`, `ui_history`, `ui_revert`, `ui_get_errors`, `data_inspect_shape`, and the note tools
`data_search_notes`, `data_list_notes` and `data_read_note` (see *Talking to your notes*; they obey the
`notes_access` choice).
Each write commits, reloads the app and returns any runtime errors the new page
raised, so the agent can fix its own mistakes. A write waits for its reload (150 ms to gather changes, the page
loading, 350 ms for late errors), so `ui_write_files` takes up to 20 files (6 MB) as **one** change: all are checked
before any is written (and put back if a write fails part way), then one commit, one reload and one report, the
housekeeping advice for all of them with each piece said once. The guidelines tell the AI to use it for a change that
needs several files (`AppState::write_files`; its schema has no `$ref`: a small model may not follow one).
Deferring the reload to the end of the AI's turn was not done: the error report after each write is how a model
finds its mistakes. Agents get the UI contract
(`src-tauri/src/mcp/guidelines.md`) as server instructions and as the
`ui://guidelines` resource.

## AI panel

Press **Ctrl+K** (or **AI → AI Panel**) and type a request in the panel on the left. With a command-line agent the app
starts it from `config.toml`, connects over the Agent Client Protocol, and passes it this app's MCP
server. Calls to the app's own tools are approved automatically (reading your notes is decided by the
*Your notes* choice, not by this); anything else (shell, file edits) that the agent asks about is put to you. How
much it asks about is up to its permission mode. Claude Code's adapter starts in `auto`, which decides much itself,
so a session whose agent offers a `default` mode is set to it before the first request (`options::ask_first_step`;
allow rules in the user's own Claude settings still apply). Codex has no such mode and is left as it is. What "don't
ask again" saves goes in `ui/.claude/`, which the watcher and the version history leave alone. With an API provider the built-in agent runs the request instead. One request is
one undo step either way. Replies are shown formatted from Markdown (`shell/markdown.js`, a small renderer
that builds the page's elements itself and never parses HTML, so a reply can't inject markup; links show
their address as a tooltip and aren't followed, except a link to a note, which opens it).

**Opening a note from an answer.** The name of a note in an answer is a button; clicking it shows that note in the notes
view, and the panel stays open. The note tools give the AI each note's `link` (see *Talking to your notes*), and
`shell/markdown.js` draws `[words](note:<id>)` as a `<button class="md-note" data-note>` (a bare UUID in a reply gets an
"open note" button too, for an AI that prints ids). It is the only link that is live; its click handler is the panel's own
(`shell/command-bar.js`), so a reply can choose an id and nothing else. The path:

1. The panel calls `note_open(id)` (`command_bar.rs`, panel-only: `capabilities/command-bar.json`, not `main.json`). The core
   looks the note up first (`missing` if it is not there: it may be in the Trash), then evals
   `window.__MALLEABLE_OPEN_NOTE__(id)` in the notes page (the id goes as a JSON string, never pasted into the script)
   and focuses the page.
2. `bootstrap.js` hands the id to the callbacks the interface registered with `appStatus.onOpenNote(cb)`, and answers the
   core with `note_open_reply(handled)`. With nothing registered yet it holds the id until the page has been loaded for
   1.5 s (3 s at most, if it has not loaded), which covers a page that is starting or reloading after an AI change, then
   answers no; a page that has been up longer answers no at once, so an interface that never registers does not make a
   click wait. The default UI registers in `features/notes/notes.js` (`openFromApp`: clear the search, select the note,
   scroll its row into view).
3. `note_open` returns `opened`, `shown`, `missing` or `replaced` (a newer click took over). On a no (or no answer within
   5 s) the core **draws the note itself**: `dialogs::note` fills in `dialog.js`, the same read-only dialog as About and
   Keyboard Shortcuts (a closed shadow root over the page, below the title bar and clear of the panel; the note's title,
   the day it changed, its text with line breaks kept and selectable, cut at 30,000 characters; Esc, Close or a click
   outside puts it away), and the call returns `shown`. So a link always does something, whatever the interface is. The
   panel says something only for `missing`. A second link replaces the dialog (its name holds the id).
   **Go to note** (the dialog's first button, focused; `noteId` in the spec, `dialog.js`) is how the user edits it: it
   closes the dialog, sets `uiState` `selectedId` to the note and `query` to empty (and drops `caret`), and reloads the
   page. That works because the default interface, and any rewrite that kept its habits, restores its open note and
   search from `uiState` at start (`features/notes/notes.js`); this is the only way to reach an interface that cannot be
   asked, the core knowing nothing of how it keeps its state. An interface that keeps its open note somewhere else comes
   back as it was. The button is there only where `window.uiState` exists, so not over a setup screen. The one place a
   core dialog does more than show text, and it only edits what the page keeps for itself (view state).

**The interface should keep the registration.** `guidelines.md` and the default UI's `FEATURES.md` say so: with it the
note opens in the notes view, and without it the user gets the read-only dialog, which cannot edit. An interface from
before this existed (the user's own, for one: the default only reaches new and reset interfaces) has none, and shows the
dialog until the AI adds it. The dialog is the core's own, so an AI-written interface can neither style nor read it
(closed shadow root), and what it shows is a note the user is already allowed to see. `note_open_reply` is the one command
of this kind the notes page may call; with no click waiting it does nothing, and all it changes is whether the core
draws the dialog after a click. Opening a note sends nothing to an AI, so `notes_access` is not involved. A reply
injected from a note could point a link at another note or label it misleadingly; that is all it can do.

To show the AI something, paste a screenshot (Ctrl+V) or drop an image on the panel: it waits as a thumbnail
above the text box (click it to remove it) and goes with your next message, up to five per message. Big
pictures are scaled down to 1568 pixels on the long side first. Claude Code and other agents that say they
take images get them as ACP image blocks; API providers get them in the message (OpenAI-style `image_url`
parts, Ollama's `images`). An AI that can't see images (an agent that says so, or an Ollama model without
the vision capability) is refused before anything is sent, and the message and images go back in the box.
OpenAI-style services don't say in advance, so the service itself answers if the model can't.

With no AI connected the panel says so and offers **Set up AI**. That, and the
panel's *AI settings* link, open the AI settings (connect, switch or remove an AI) in a modal inside the panel,
over the dimmed conversation (**Close** or Esc dismisses it). **Remove** takes a second click, and Cancel, Back or Close while a
connection is being tested connects nothing. Changing the AI starts a new session, since the old one
belonged to the old AI.
Next to *AI settings* a **Model & level** button, shown when the AI has something to choose, opens a second modal with
a **Model** drop-down and a **Level** drop-down (the thinking or effort setting, whatever the AI calls it; clicking the
dimmed area also closes this one). The AI is started in the background when the panel opens
(a process for a command-line agent, a request for the model list for an API provider; no tokens either way) so the
button is there before you type. A pick takes effect from the next request without losing the conversation, is
remembered per AI, and can only be changed while no request is running.
* **Command-line agents** report their own options over ACP session config options, so the drop-downs show whatever
  the agent offers: Claude Code lists its models and low/medium/high/xhigh/max effort, and an agent that offers
  neither shows nothing. Picks are kept in `[agent.choices.<name>]` and applied again when that agent next starts.
* **API providers** (Ollama, OpenAI and the like): the model list comes from the service (Ollama models that can't use
  tools, and obvious embedding/image/speech models, are left out), and a pick is saved as that provider's `model`.
  Thinking is only offered where it can work: for Ollama, models with the `thinking` capability get Default / On / Off
  (`think` in the request), gpt-oss models get Default / Low / Medium / High; for OpenAI-style services Default / Low /
  Medium / High is offered as `reasoning_effort`, which not every model accepts. Default sends nothing, and a refusal
  over the setting says to set it back. The thinking pick is kept in `[agent.choices.<name>]`.

While the AI starts, the panel shows the start in place of the conversation: each step with its time (for a
command-line agent: starting the program, waiting for the agent to answer, opening a session with the app's tools,
restoring your model and level; for an API provider: connecting the app's tools, asking the service for its models),
a note when a step takes more than 15 seconds (installing or updating the agent) with **Start again**, and
under *Details* the command, the program found on PATH, the folder, the agent's name and version, and the last lines
the agent printed. The text box stays usable: a message sent during the start goes as soon as the AI is ready. A start
that fails stays on screen with its error and the step it stopped at, with **Try again**, *AI settings* and
*Copy details*. Afterwards, clicking the status in the panel's header shows how the last start went. The core keeps
the report (`acp/startup.rs`) and sends it whole as the panel's `startup` event whenever it changes; `acp_startup`
(panel-only, like the other agent commands) returns it to a panel that has just loaded. Starting a new session drops
an agent that is still starting, so Start again does not leave a stuck one running.

**Why a command-line agent starts quickly (`acp/launcher.rs`).** Run as `npx -y <package>`, the agent took about 1.5 s
to its first answer even when nothing had to be downloaded (npx loads npm, asks the registry for the newest version,
and starts the program through two more shells), and 8 to 18 s on the first start after each new release. So a preset
of exactly that shape (`npx`, `-y` or `--yes`, a package from the registry, then the agent's own arguments; the
built-in Claude Code and Codex presets are) is run from a copy the app keeps in `<home>/agents/<package>/` and
started with `node` directly: about 0.35 s to the first answer, and about 1 s for the whole start instead of about 2.4 s.
The first start installs the package with `npm install --prefix` (about 7 to 15 s; the Claude adapter is around 450 MB
because it carries Claude Code itself). After that the newest version is looked for at most once a day, which takes
about a second when there is nothing new; a package asked for with an exact version (`npx -y pkg@1.2.3`) is installed
once and kept. The start report has a *Getting the agent ready* step saying which of these happened. Anything that goes
wrong falls back to the old way: a failed first install starts the agent with `npx` as configured, and a failed check
for a newer version keeps the copy that works and tries again in an hour. The install runs on a thread of its own, so
replacing the session (New session, another AI) while it runs does not kill npm halfway. Any other command (`gemini`, a
path, `npx` with other flags) is started as written. The `agents/` folder holds no notes and can be deleted at any
time; it is fetched again at the next start. It needs Node.js and npm on PATH, as `npx` did.
On Windows, while the panel is open the title bar's logo and menu buttons sit just past its right edge (and
slide with it as it opens and closes): the panel is a separate native view that is always drawn above the
page, and the menus are drawn inside the page, so a dropdown over the panel would open behind it. The panel's
header is the same height as the title bar and drags the window like it (double-click maximises).

## Development and testing

- `cargo test` covers the database, path jail, protocol handler, reload bus, git snapshots, provider
  settings (keys kept out of `config.toml`), the SSE and Ollama stream parsers, the housekeeping
  nudges, and two integration suites: the MCP tools through a real rmcp client
  (`tests/mcp_tools.rs`) and the built-in agent plus setup probes against scripted fake
  OpenAI-style and Ollama servers (`tests/ai_chat.rs`). Both drive the real tools over a fake page.
- To try the app without touching your real data, run it with
  `MALLEABLE_NOTES_HOME=<temp dir>` (put `welcome_done = true` and a non-default `[mcp] http_port` in its
  `config.toml` to skip the welcome screen and avoid clashing with a running instance).
- To inspect the live WebView, start the app with
  `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333`. Any Chrome
  DevTools Protocol client can then evaluate JS in `http://ui.localhost/` (the UI),
  `http://tauri.localhost/command-bar.html` (the AI panel) or
  `http://tauri.localhost/onboarding.html` (the setup screen; it takes the place of the UI page in the main window while open). In debug and release
  builds, **UI → Developer Tools** opens DevTools directly.
- To see exactly what a model streams back, run with
  `RUST_LOG=info,malleable_notes_lib::ai::chat=trace` (logged to stdout; it includes the UI source the model is
  working on, so don't paste it around).
- **The log.** `<home>/app.log` (the temporary folder's `malleable-notes.log` if the home folder can't be used),
  1 MB and one older file. It always holds `warn,malleable_notes_lib=info`, whatever `RUST_LOG` says, because users
  send it: don't log note text, keys or whole addresses a page chose (`applog::site`). A failed start, or a panic
  before the window is up, also puts up a message box.
- At startup the app removes any `*.lock` a crash left in `ui/.git` (`Snapshots::open_or_init`), or Revert,
  Restore and Reset would stay broken.
- The UI repo pins `core.autocrlf=false`, so files keep their exact bytes even when the
  system git config converts line endings. This matters for exact-match patches.

## Security model

- File tools and the `ui://` protocol resolve every path inside `ui/`. They reject `..`,
  absolute paths, symlink escapes, the error log, every name starting with `.` (`.git` among them) and the
  files command-line agents obey (`CLAUDE.md`, `AGENTS.md`, `AGENTS.override.md`, `GEMINI.md`, `opencode.json`; `AGENT_FILES` in
  `jail.rs`). A path is checked as written and again as it resolves, because Windows short names (`GIT~1`) lead
  into `.git`.
- **Why those names:** a command-line agent is started in `ui/`, and Claude Code loads project settings from
  there, hooks included, which run as soon as a session starts. So a file in that folder must not be something an
  AI can write with tools that are approved without asking. Don't loosen this without moving the agent's folder
  or turning its project settings off.
- **Programs in that folder.** For the same reason, Windows would look in `ui/` for a program before PATH, so
  `acp/process.rs` sets `NoDefaultCurrentDirectoryInExePath=1` for the agent and everything it starts. The write
  tools take only web file types (`WRITABLE_EXTENSIONS` in `state.rs`), and refuse a file that starts with `#!`:
  programs built on `cross-spawn` search the current folder whatever that variable says, and would run such a
  `git.js` with Node. Not covered: what an agent writes with its own file tools (its permission settings decide),
  and a program that finds a `.js` there by name and hands the full path to a shell. Tests that need Windows'
  normal lookup must not inherit the variable (Claude Code's own shell sets it; `e2e/support/app.ts` removes it).
- **Auto-approval** (`is_own_tool` in `acp/mod.rs`) takes only what matches the app's own registration: a tool the
  MCP server lists, from the server handed to the session, answered "once". It rests on the agent telling the
  truth; an agent that lies can act without asking anyway.
- The CSP is sent as a response header, so AI-written HTML can't weaken it. It
  allows no network access beyond the app and Tauri IPC. Navigation away from the UI
  origin and new windows are blocked, and WebRTC is disabled. Only the Rust core talks to
  an AI provider, and only the one you configured.
- **The web views have no route to the network** (`src/webview_args.rs`): all traffic goes to a proxy
  that does not exist. The page rules above are not enough on their own: on Windows a download link, a
  redirect the guard cancels and a speculation-rules prefetch each still sent a request, and a preconnect
  hint opened a connection. `e2e/tests/security.spec.ts` tries each of these. **It is tested on Windows
  only.** macOS (14 or newer) and Linux are given the same proxy, but that has never been run, so don't
  rely on it there yet.
- **The ways out for the notes page** are a web link or an attached file the user agrees to on the link card (see
  *Links* and *Attached files*). A file the interface made could fetch something once opened elsewhere; the card
  is the guard.
- **Libraries** (`src/libraries.rs`) run in the notes page with its access to your notes. Only the core
  downloads them, from the npm registry, only for the Libraries screen, checked against the registry's
  checksum. The record of what was added is kept outside the UI folder. None of this can tell whether a
  library is honest.
- The notes page can delete (to the Trash) and overwrite (keeping history), never erase for good. It can add
  attached files, not remove them, and can't open one without the user agreeing (see *Attached files*).
- **Menu actions are open to the notes page** on Windows, where the title bar is part of it (`menu_action`). So an
  item that does something worth guarding only opens a screen (Export, Start Over, Reset to Default UI, the HTTP
  token), and opening a folder is rate-limited. The page can still close the app: the window buttons are its own.
  `appStatus` says that the AI had an error, never the error's text (`Status::for_interface`).
- No shell or SQL tools. All data access goes through typed, validated Rust
  commands. `data_inspect_shape` returns structure only, never note text (and less than that to an AI that may not
  read notes); the note tools return note text
  only when `notes_access` allows it for that caller (see *Talking to your notes*), in small pieces, and every
  filter is a bound parameter (the one thing put into the SQL, a field name in `meta`, is checked first).
- **Both MCP transports want the token** in `~/.malleable-notes/mcp-token`: HTTP as a bearer token,
  and the local socket (which the stdio bridge uses) as the first line of every connection, before
  any MCP message. On Linux that socket has no file permissions (it is in the abstract namespace), so
  without the token any user on the machine, or a sandboxed app, could rewrite the UI. A program
  running as you can still read the token, but it could also write the UI folder directly.
- Window capabilities: the AI-written UI can only call the data, error-reporting
  and escape-hatch commands (and `voice_transcribe`, which takes a recording and nothing that chooses a program,
  model or address: see *Speech to text*; and `speech_speak` and `speech_voices`, the same for reading aloud). Only the AI panel (matched by web view label, not by window) can drive the agent.
- **The agent's events have secret names.** Tauri delivers an event to every web view that listens for its
  name, whatever web view it was sent to, and the AI-written UI shares the panel's window. So the agent's
  progress events (reply text, tool calls and their arguments, permission prompts) are named
  `acp:<key>:update`, `acp:<key>:permission` and so on, with a random key made each time the app starts.
  Only the panel can ask for the key (`acp_subscribe`, granted in `command-bar.json` alone), so the UI's
  own code can't name the events to listen to them. Pages can also only listen, not send
  (`core:event:allow-listen`, not `core:event:default`), so the UI can't fake a permission prompt or a
  reply in the panel either.
- **Setup runs in the main window, so it is guarded by a key, not by window.** Tauri scopes commands per
  window, and setup needs operations the AI-written UI must never reach: they take a server address
  and make the app contact it (a rogue UI could use that to send note text anywhere, defeating the CSP)
  and they change which AI is used. So every setup operation goes through one command, `setup_call`.
  What the window is showing does not say who sent a request: the notes page can open a screen and still
  have requests on their way when it arrives (checking only the page, that worked every time it was tried).
  So the core puts a random key, new at each start, in the setup page's address (`SetupMode::url`), the
  page sends it with every call, and a call from the main window without it is refused. Don't put the key
  anywhere the notes page could read it (an event, a command's result, a log it can reach). `setup_call`
  also refuses unless the window is showing the setup page and setup is active, and the navigation guard
  only lets the window reach that page, by that exact address, when the core asked for it. Tested live
  (`e2e/tests/setup-key.spec.ts`, `security.spec.ts`) and in unit tests.
  From the setup page the app can open exactly the "get a key" pages of the listed providers (plus the
  Ollama and LM Studio download pages) in the system browser, nothing else.
  The AI panel's settings view calls the same command. It is recognised by its web view label and its
  bundled address (the UI's page has neither), and it may run only the connection operations: look up, test,
  add, switch and remove an AI. The welcome flow, the base look, Start Over and leaving the screen stay on the
  setup page. Unit tests cover which caller may run which operation.
- API keys are kept in `secrets.toml` (or an environment variable) and are never returned to a page:
  the overview only reports whether a key exists.
