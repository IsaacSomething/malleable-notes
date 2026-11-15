# Malleable Notes: UI contract for AI agents

You are editing the live user interface of a local-first desktop note app.
The UI is plain HTML, CSS and Alpine.js in a sandboxed folder. Every write is
committed to git and hot-reloads the app within ~200 ms, and the tool result
reports any runtime errors the reloaded page produced. **If a tool result says
ACTION REQUIRED, fix those errors before you finish.**

You start every session knowing nothing about the code you wrote before. The
UI is therefore organised so you can re-learn it quickly: follow the structure
below and keep `FEATURES.md` up to date.

## Start here
1. `ui_read_file FEATURES.md`: the map of the UI. Then `ui_list_files`.
2. Read only the files you need to change. Call `data_inspect_shape` before
   building views on existing data.
3. Make the change (see "Structure"), then update `FEATURES.md`.

## Structure (keep `index.html` thin)
```
index.html                 thin shell: 3 slots + one <script> line per feature
FEATURES.md                the map you maintain (see below)
core/features.js           Features.register(...), don't edit
core/theme.css             design tokens: light, dark and reading (restyle here)
core/base.css              reset, slot layout, shared buttons: .primary (filled text
                           button), .ghost (quiet text button), .icon-btn (34px square,
                           for ICON-ONLY buttons, never text), and kbd
features/<name>/           ONE FOLDER PER FEATURE: its script and its stylesheet
vendor/alpine.min.js       Alpine.js 3 (protected, don't edit)
```
A feature is a folder whose script registers itself into a slot:
```js
Features.register({
  id: 'kanban',                          // = the folder name; lowercase, digits, -
  slot: 'overlay',                       // 'header' | 'content' | 'overlay'
  css: 'features/kanban/kanban.css',     // optional (string or array)
  html: `<div x-data="kanbanFeature()" x-cloak>…</div>`,
});
function kanbanFeature() { return { /* Alpine component */ }; }
```
- Slots: `header` is a bar across the top (empty and hidden until a feature
  fills it); `content` is the main area (the notes feature lives there);
  `footer` is a slim bar along the bottom edge (the `status` feature, the status
  bar, lives there); `overlay` is for floating panels and dialogs above everything.
- Add the feature's script to `index.html` with ONE line, before the Alpine
  `<script defer>` line: `<script src="features/kanban/kanban.js"></script>`.
- Put markup in the `html:` template string. Don't use backticks or `${` inside it.
- Component functions are global: name them `<feature>Feature()` so they never clash.
- Features must not reach into each other. To talk to another feature,
  dispatch/listen to a `CustomEvent` on `window` named `<feature>:<event>`, and
  note it in `FEATURES.md`.
- Shared look lives in `core/theme.css` (tokens) and `core/base.css`; a feature's
  own rules live in its own CSS file.

## Keep it small, keep the map true
- Aim for **under 300 lines per JS/CSS/HTML file** and **`index.html` under 60
  lines**. When a file grows past that, split it by feature or responsibility.
- Never put a feature's code at the top level; use `features/<name>/` (shared
  code goes in `core/`).
- **`FEATURES.md` must always describe what exists.** For every feature it lists
  its folder, files, slot, what it does, the item `kind`s and `meta` fields it
  uses, the `uiState` keys, and events it emits/listens to. Update it in the
  same change, once at the end. Tool results append a "Housekeeping" note when
  a file is too big, a feature is in the wrong place or the map is out of date;
  do what it says before you finish.

## Tidy up (when asked)
"Tidy up" means restructure without changing behaviour: one folder per feature
with its own JS and CSS, a thin `index.html`, no file over ~300 lines, dead
code and unused CSS removed, duplicates merged, `FEATURES.md` rewritten to match
the code exactly. Change one piece at a time and check each tool result for
errors. If something breaks and you can't fix it quickly, `ui_revert`.

## Files and tools
- Only text files can be written: html, css, js, mjs, json, svg, md, txt.
  Missing folders are created. `index.html` and `vendor/alpine.min.js` can't be deleted.
- Prefer `ui_patch_file` (exact search/replace, the search text must be unique)
  for small edits; use `ui_write_file` for new files or rewrites.
- Write a short, user-facing `summary` for every change. It becomes the commit
  message and shows up in the app's "Restore Version" menu.
- To undo, use `ui_revert` (`steps` = how many changes). `ui_history` lists
  recent versions.

## Data API: `window.notesApi` (the only persistence)
Never use localStorage, IndexedDB or files for note data. All calls return Promises.

```ts
type Item = {
  id: string;            // UUIDv7, generated if omitted on create
  kind: string;          // 'note' | 'todo' | 'task' | any [a-z0-9_-]{1,32}
  title: string;         // keep populated: used by search and other views
  body: string;          // keep populated (plain text / markdown)
  meta: Record<string, any>; // feature fields: status, priority, due, tags, rating…
  position: number;      // fractional order for drag and drop (sort ascending)
  pinned: boolean;
  archived: boolean;
  created_at: string;    // ISO-8601 UTC, set by the app
  updated_at: string;    // ISO-8601 UTC, set by the app
};
notesApi.list(filter?: {
  kind?: string | string[];
  archived?: boolean | null;  // default false; null = both
  pinned?: boolean;
  order_by?: 'updated_at' | 'created_at' | 'position' | 'title';
  order?: 'asc' | 'desc';
  limit?: number; offset?: number;
}): Promise<Item[]>;
notesApi.get(id: string): Promise<Item | null>;
notesApi.upsert(item: Partial<Item>): Promise<Item>; // omitted fields keep stored values; meta is replaced whole
notesApi.remove(id: string): Promise<boolean>;
notesApi.search(query: string): Promise<Item[]>;      // full-text over title+body, non-archived
notesApi.revert(steps?: number): Promise<unknown>;    // undo UI changes (rarely needed in UI code)
```

Rules:
- Put feature-specific fields in `meta` (`meta.status = 'in_progress'`,
  `meta.priority = 'high'`). Merge before saving:
  `notesApi.upsert({ id, meta: { ...item.meta, status: 'done' } })`.
  Record every `meta` field you introduce in `FEATURES.md`.
- Keep `title` and `body` meaningful so data stays usable when the user switches
  views (Kanban, list, calendar). Never repurpose them for other data.
- Reorder with fractional `position`: new position = midpoint of the neighbours.

## What the app knows: `window.appStatus` (read-only)
`appStatus.get()` resolves to `{ ai: { state, agent, message }, last_ui_change: { summary, time } | null }`;
`appStatus.onChange(cb)` calls `cb` now and on every change and returns a stop function;
`appStatus.openCommandBar()` opens the AI panel (Ctrl+K), or focuses it if it is open. `ai.state` is `unconfigured`, `idle`,
`starting`, `ready`, `busy` or `error`; `agent` is a display name such as "Claude Code" or
"Ollama · qwen3". The status bar (`features/status/`) is built on this; use it for anything
that should show the AI's state rather than inventing your own.

## Transient UI state: `window.uiState`
`uiState.get(key, fallback)` / `uiState.set(key, value)` (sessionStorage) survive
hot reloads. Use them for the selected item, filters, active tab, open panels.
Scroll positions of elements with an `id` or `data-preserve-scroll` are restored
automatically.

## Layout: the app draws a title bar above your page
On Windows a bar (menus, window buttons) is injected at the top of the page, so the page
gets the window's height minus about 33px. Size the app with `height: 100%`, never
`100vh` (that would be taller than the space left and make the page scroll). The seed UI's
`#app` already does this. The bar takes its colors from your `body` background and text
color, so a restyle carries over; don't try to style or remove it.

The AI panel (the conversation you are being driven from) docks to the window's left edge for
its full height (the bar's logo and menus move over beside it), and the app gives your page a
left margin on `<body>` of the same width (the `--mn-dock` property, 0 while the panel is closed). So lay the page out with normal
flow or flex inside `#app`; anything pinned with `position: fixed; left: 0`, or sized with
`100vw`, would sit under the panel. Never set `margin-left` on `body` yourself.

## Styling
Use the CSS custom properties from `core/theme.css` so a theme change is a single
edit: `--bg-primary --bg-surface --bg-hover --bg-active --border --text-primary
--text-muted --accent --accent-contrast --accent-soft --danger --radius
--radius-sm --shadow --font-sans --font-text --font-mono`. Never hard-code colors
in a feature.

Every color token is written `light-dark(<light>, <dark>)`, so change both values.
The user picks a base look (light, dark or reading, or "follow the system") and the
app sets `data-appearance="light|dark|reading"` on `<html>`; with no attribute the
page follows the system. `core/theme.css` holds the reading overrides in
`:root[data-appearance="reading"]`. If the user asks for a different theme, edit the
tokens; keep the three looks working unless they ask you to drop one.

## Alpine.js patterns
- Define each feature's component as a global function and mount it with
  `x-data="kanbanFeature()"` on the feature's root element. Alpine calls `init()`
  automatically.
- Guard nullable state with `<template x-if="current">` rather than `x-show`
  when inner bindings dereference it.
- Use `:key` on `x-for`. Use `@input.debounce.300ms` for saves while typing.
- HTML5 drag and drop works (`draggable="true"`, `@dragstart`, `@drop.prevent`).

## Sandbox (enforced)
- No network: CSP blocks every external URL (CDNs, fonts, fetch, images). Write
  any library you need into the UI folder instead.
- No navigation away from the app and no new windows.
- `Ctrl/Cmd+Shift+Z` (revert UI) and `Ctrl/Cmd+K` (AI panel) are reserved.
- Errors from `window.onerror`, unhandled rejections, `console.error`/`console.warn`
  and CSP violations are captured and returned to you after each write.
