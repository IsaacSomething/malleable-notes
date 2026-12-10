# Feature map

This file is the map of the app's interface. **Read it first; update it with every change.**
(It is written for the AI that edits this app, and doubles as a table of contents for a human.)

## Structure

- `index.html`: a thin shell. Four empty slots (`#slot-header`, `#slot-content`, `#slot-footer`, `#slot-overlay`),
  the shared stylesheets, and **one `<script>` line per feature**. Keep it small.
- `core/features.js`: `Features.register({ id, slot, css, html })`, how a feature puts itself on the page.
  Slots: `header`, `content`, `footer` (a slim bar along the bottom edge), `overlay`.
- `core/theme.css`: design tokens (colors, radii, fonts). Every colour is `light-dark(light, dark)`.
  The app sets `data-appearance="light" | "dark" | "reading"` on `<html>` from the user's base-look
  choice (none = follow the system); the reading overrides live in this file. Restyle the app by editing these,
  always for all three themes (light, dark, reading): the user switches between them from the UI menu.
- `core/base.css`: reset, slot layout, shared `.icon-btn`, `.ghost`, `.primary`, `kbd`.
  `#app` is `height: 100%`, not `100vh`: the app draws a title bar above the page (see the guidelines).
- `core/note-text.js`: `NoteText(element)` makes an editable text box that draws attached pictures where the text
  refers to them (a `<textarea>` can't). It has a textarea's `value`, `selectionStart`, `selectionEnd`,
  `setSelectionRange()`, `focus()` and `input` events; give it its text with `show(noteId, text)`. Use it for any
  box a picture may go in. Don't change what's inside it, or reuse its box for another note (undo would cross over).
- `features/<name>/`: one folder per feature (its script, its stylesheet).
- `vendor/alpine.min.js`: Alpine.js 3. Never edit.

## Features

### notes: `features/notes/`
- Files: `notes.js` (markup + the `notesFeature()` Alpine component), `attach.js` (`noteAttachments()`, part of
  that component: attaching files), `format.js` (`noteFormat()`, also part of it: the list's text), `save.js`
  (`noteSaving()`, also part of it: saving the open note), `notes.css`.
- Slot: `content`.
- What it does: note list (every note is loaded, but only the first 400 characters of its text, `PREVIEW_CHARS` in `notes.js`, so the page stays quick with thousands of long notes; a note is read whole with `notesApi.get` when opened; rows are drawn as you scroll) with search (the app's, which also finds archived notes: `include_archived`) and delete; a plain-text title and body editor with autosave.
  A note that can't be saved stays open until it can be: call `keepSaved()` before leaving one. Typing is saved
  after a short pause, at least every 2 seconds, and on `pagehide` (the app sends one before it closes).
  Delete moves the note to the app's Trash; History opens the app's screen of its earlier versions
  (`notesApi.showHistory(id)`).
  Keeping it quick: `notes` is held newest first (`load`, `createNote` and `replace` keep it so) and never sorted
  again, because a getter runs at every access; a save goes through `replace(saved)`. The word count is made a few
  times a second while typing (`countSoon`), not at every key, and the status event is fed by watching
  `notes.length`, not `notes` (a watch on an object reads all of it at every change).
  Files are attached by pasting or by dropping them on the editor (`notesApi.attach`), with no button for it;
  each adds a line to the body. Pictures show in the text where that line is (double-click asks to open one);
  other files stay as their line, and are listed under the text to open.
- Data: items of `kind` `note` using `title`, `body`. No `meta` fields. There is no archive and no pinning: items
  with `archived` or `pinned` set are listed (newest change first) and searched like the rest.
- Transient state (`uiState` keys): `query`, `selectedId`, `caret`.
- Events emitted: `notes:status` on `window`, `detail: { count, words, edited }`: how many notes the
  list shows, and the open note's word count and last-saved ISO time (both `null` when no note is open).
  The editor has no footer of its own; the status bar shows those two. Listened to: none on `window`, but it
  registers `appStatus.onOpenNote(cb)` in `init()`: the app asks the interface to show a note when the user clicks
  the name of one in an answer in the AI panel. `openFromApp(id)` clears the search, selects the note and scrolls
  its row into view. Keep that registration in any rewrite: without it the app shows the note read-only in a
  dialog instead of opening it here.

### status: `features/status/`
- Files: `status.js` (markup + the `statusFeature()` Alpine component), `status.css`.
- Slot: `footer` (the status bar).
- What it does: left, the AI's state (a dot plus "Claude Code · ready / working… / error", or "No AI connected";
  clicking opens the Ctrl+K AI panel, or closes it if it is open); next to it, the last change an AI made to this UI with an Undo link
  (only while that change is the newest version). Undo asks first, in a confirm dialog naming the change (Cancel is
  focused; Esc or a click outside cancels); the Ctrl+Shift+Z shortcut does not ask. Right, from the notes feature: the open note's word count and
  "Edited 3 h ago" (only while a note is open), then the note count.
- Data: none of its own. It reads `window.appStatus` (`get()`, `onChange(cb)`, `openCommandBar()`), provided by the core.
- Transient state: none.
- Events emitted: none. Listened to: `notes:status`.

## Data fields in use (`meta`)

None yet.

## Notes for the next change

- Add new features as `features/<name>/`, a `<script>` line in `index.html`, and an entry above.
- Keep each file under about 300 lines; split by feature when it grows.
