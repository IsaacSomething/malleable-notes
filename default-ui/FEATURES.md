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
- `core/markdown.js`: `Markdown.render(text)` returns DOM nodes (never parses HTML). Web addresses become
  real `<a href>` links, which the app asks about before opening them in the browser.
- `features/<name>/`: one folder per feature (its script, its stylesheet).
- `vendor/alpine.min.js`: Alpine.js 3. Never edit.

## Features

### notes: `features/notes/`
- Files: `notes.js` (markup + the `notesFeature()` Alpine component), `notes.css`.
- Slot: `content`.
- What it does: note list with search, pin, archive and delete; a title and body editor with autosave, and a
  Preview button that shows the body as Markdown (links clickable) with `core/markdown.js`.
- Data: items of `kind` `note` using `title`, `body`, `pinned`, `archived`. No `meta` fields.
- Transient state (`uiState` keys): `query`, `selectedId`, `showArchived`, `caret`, `preview`.
- Events emitted: `notes:status` on `window`, `detail: { count, archived, words, edited }`: how many notes the
  list shows, and the open note's word count and last-saved ISO time (both `null` when no note is open).
  The editor has no footer of its own; the status bar shows those two. Listened to: none.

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
