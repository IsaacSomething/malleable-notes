# Malleable Notes — fixes to do

A hardening + bug backlog from a full review (performance, bugs, security). Ordered by priority.
`[v]` = verified by reading the code, `[a]` = agent-reported, consistent with the code. Effort: **S** < 30 min,
**M** ~1–3 h, **L** ~half-day+ (mostly the Windows/process and event-isolation work).

**The core is in good shape.** Already verified correct and *not* on this list: the path jail (`jail.rs`), the
`setup_call` capability gate (`onboarding.rs`), secrets isolation (keys only in `secrets.toml`/env), the
header-injected CSP (`protocol.rs`), the navigation guard (`lib.rs:51`), parameterized + whitelisted SQL
(`db.rs`), defensively-written model-stream parsing (`chat.rs`), and the snapshot/backup design. These are the
*remaining* seams.

## Before you start (build/test notes)
- The running app **locks `target/debug/malleable-notes.exe`** — close it before `cargo build/test`, or use a
  separate `CARGO_TARGET_DIR`.
- Preview-without-disturbing-your-app recipe: `TAURI_CONFIG='{"identifier":"dev.malleablenotes.preview"}'
  CARGO_TARGET_DIR=<scratch>/target cargo build --bin malleable-notes --bin malleable-notes-mcp`, then run that exe
  with `MALLEABLE_NOTES_HOME=<scratch>/home` and
  `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333`; drive it over CDP (`ui.localhost` page,
  `tauri.localhost/command-bar.html` panel). Stop it by filtering processes on the scratchpad path, never by name.
- `cargo test --lib` after each change (doesn't need the locked exe); full `cargo test` needs the exe free.

---

## P0 — Critical

### [x] 1. `acp:*` agent events leak to — and can be forged by — the AI-written UI `[v]` · **L**
**Done 2026-11-18, written but not yet built or run.** Names are `acp:<32 hex>:update` etc. (`#` is not a legal
Tauri event name, `:` is); the prefix comes from the new panel-only `acp_subscribe`. Both capability files are now
listen-only. `command-bar:shown` keeps its fixed name: it only says the panel opened, and nothing can forge it now.

**Where:** `capabilities/main.json:6` (`core:event:default`), emit in `src-tauri/src/acp/mod.rs:124-137`
(`emit_to(BAR, …)`), listen in `shell/command-bar.js`.
**Why:** `emit_to(BAR, …)` does **not** isolate in Tauri 2.12 — a listener with the default `Any` target in *any*
webview matches every emit (see Tauri `event/listener.rs` `match_any_or_filter`). A malicious/prompt-injected
AI-written UI can `listen('acp:update' | 'acp:permission' | …)` and read the agent's messages, tool-call
titles + **arguments** (file paths, file contents, `data_inspect_shape` output), and permission requests; and
with `allow-emit` it can **forge** `acp:permission`/`acp:done` into the panel (fake prompts / fake output).
**Fix (two parts):**
1. *Stop forging* — in `main.json`, replace `core:event:default` with listen-only
   (`core:event:allow-listen` + `allow-unlisten`). The main webview never emits (it uses `invoke` for
   `report_ui_error`/`ui_ready`). Keep `setup:goto` working (the setup page, same `"main"` label, listens for it).
2. *Stop reading* — add a per-session random **nonce** to the agent event names (`acp:update#<nonce>`, etc.). The
   panel gets the nonce only via a panel-only command (the `acp_*` commands are already granted to `command-bar`
   only). The AI UI can't name the event to listen or guess it to forge.
   Touch: `acp/mod.rs` (emit helper + return the nonce from `acp_status` or a new `acp_subscribe`),
   `shell/command-bar.js` (listen with the nonce), `capabilities/main.json`, `capabilities/command-bar.json`.
**Verify:** from the `ui.localhost` page, `__TAURI__.event.listen('acp:update', …)` and
`.emit('acp:permission', …)` receive/inject **nothing**; the panel still streams normally; a real `claude` prompt
works end-to-end. Update the README that currently documents this as a known limitation.

---

## P1 — High

### [ ] 2. Daily backup `VACUUM INTO` freezes all note ops `[v]` · **M**
**Where:** single `Connection` behind one `Mutex` (`src-tauri/src/db.rs:164`); `backup_to` runs `VACUUM INTO`
under it (`db.rs:427`), called from the hourly backup thread (`src-tauri/src/backup.rs:74`).
**Why:** `VACUUM INTO` reads the whole DB; on a large `notes.db` every `items_list`/`search`/`upsert` blocks on
the lock until the copy finishes. WAL doesn't help with one connection.
**Fix:** give the backup its own read-only `Connection` (or use SQLite's online-backup API on a second handle) so
writers aren't blocked. The backup already runs on its own thread.
**Verify:** drive the app while a backup runs on a large DB — the note list/search stay responsive.

### [ ] 3. Agent subprocess orphaned on app exit `[v]` · **L** (Windows job-object part)
**Where:** `src-tauri/src/lib.rs:401-408` (`RunEvent::Exit` → `hub.new_session()`), `acp/mod.rs:167-176`,
`acp/process.rs:77` (`kill_on_drop`).
**Why:** exit only *sends* `Cmd::Shutdown` on a channel and returns; the real kill lives on the detached
`ai-agent` thread's stack, which is torn down without unwinding — so `npx`/`node` keeps running and accumulates
across restarts (no tree-kill on Windows; npx wrappers don't propagate stdin-EOF reliably).
**Fix:** keep a kill handle on `AgentHub`; in the Exit handler, synchronously `start_kill()`/wait before
returning. On Windows, assign the child to a Job Object with `KILL_ON_JOB_CLOSE` so the whole `npx → node` tree
dies with the app.
**Verify:** connect Claude Code, close the app, confirm no orphaned `node`/`npx`
(`Get-CimInstance Win32_Process | ? CommandLine -match 'claude-agent-acp'`).

### [x] 4. MCP local socket is unauthenticated `[v]` · **M**
**Done 2026-11-18, written but not yet built or run.** First line on the socket must be
`malleable-notes-auth <token>`; the app answers `ok`/`denied` before MCP starts (`mcp/socket.rs`, unit-tested over
a duplex, including that nothing after the line is consumed). The bridge reads `mcp-token` and sends it; the token
is now loaded once at startup for both transports (it used to be HTTP-only). `token_matches` moved to `mcp/mod.rs`.
Caveat: a same-user program can read the token file and write `ui/` directly, so this closes cross-user and
sandboxed access (notably Linux's permission-less abstract socket), not same-user malware. #11 (token file perms)
completes it on Unix. A bridge from before the token sends an MCP request as its first line; the app answers it with
a JSON-RPC error ("older than the app…") that the MCP client shows, instead of a bare `denied`.

**Where:** `src-tauri/src/mcp/socket.rs:31`; pipe name in `src-tauri/src/paths.rs` (username + FNV hash of home).
**Why:** accepts every connection and serves the full tool set (read/write/delete UI files, `data_inspect_shape`)
with no token/peer check — unlike the token-gated HTTP transport. Any local program running as the user (e.g. a
compromised npm dep) can rewrite `index.html` with JS that then runs in-app with full note IPC.
**Fix:** require the same bearer token on the socket handshake (the `malleable-notes-mcp` stdio bridge passes it
too), or set a restrictive pipe DACL / verify the peer's owning PID.

---

## P2 — Medium

### [ ] 5. FTS re-indexes the full note body on every metadata-only update `[v]` · **M**
**Where:** `db.rs:346` (UPDATE always lists `title=?3, body=?4`), trigger `AFTER UPDATE OF title, body`
(`db.rs:61`).
**Why:** SQLite fires `UPDATE OF` on columns *present in SET*, not on value change — so pin/archive/reorder
re-tokenizes title+body each time (reordering 30 Kanban cards = 30 re-index ops; pinning a 1 MB note re-tokenizes
1 MB).
**Fix:** build the UPDATE dynamically from only the supplied fields (omit `title`/`body` when unchanged).
**Verify:** unit test — only `pinned` changes ⇒ FTS row untouched (search still works, no re-tokenize).

### [ ] 6. Blocking rusqlite/git2/fs calls run on the shared async runtime `[v]` · **M**
**Where:** `src-tauri/src/commands.rs:22-44` (item commands), `ui_history`, `app_status`; MCP tool handlers in
`mcp/tools.rs`. Contrast the correct `spawn_blocking` in `lib.rs:251` and `watcher.rs:69`.
**Why:** `async fn` commands calling blocking rusqlite/git2 stall tokio workers they share with streaming, reload,
and the MCP HTTP server — compounds #2.
**Fix:** wrap DB/git/fs work in `tauri::async_runtime::spawn_blocking`, or make the DB commands synchronous
`#[tauri::command] fn` (Tauri runs those on its own thread pool).

### [ ] 7. Status-bar poll opens the git repo + revwalk every 1.5 s `[v]` · **S–M**
**Where:** `src/bootstrap.js:56` (poll `app_status` @1500 ms) and `src/titlebar.js:401` (@2 s); each →
`last_ui_change → history(1)` (`commands.rs:107`) → fresh `Repository::open` + revwalk (`snapshot.rs:99`).
**Why:** a git repo opened ~40×/min forever, on the async runtime.
**Fix:** memoize the last-commit summary and invalidate it from `on_ui_change`; and/or cache the opened
`Repository`. Pairs with #6.

### [x] 8. Stale agent session clobbers the current session's status line `[v]` · **S**
**Done 2026-11-18, written but not yet built or run.** `set_session_status(epoch, …)` for every status a session
sets itself (connected/busy/ready, and its idle/error when it ends); the epoch is checked and the event sent under the
status lock, so the check can't race `new_session`. Also keeps the "Model & level" ghost from vanishing early.

**Where:** un-epoch-guarded `set_status("ready", …)` in `acp/mod.rs:368` (`run_api`) and `session_loop` (~`:578`);
contrast the guarded `publish_options` (`:208`). *(Introduced with the model-picker work.)*
**Why:** open panel (warm-start connects A), switch to B immediately; A's slow start finishes and sets
"Connected to A", masking B's state (incl. a B error).
**Fix:** add an `is_current(epoch)`-checked `set_status` and use it for the per-connection/per-turn updates.

### [ ] 9. CLI agent cancel can hang the panel forever `[v]` · **S–M**
**Where:** the `Cmd::Cancel` arm in `acp/mod.rs` (~`:626`) sends `CancelNotification` and keeps awaiting the
prompt future.
**Why:** if the agent ignores cancel, `acp:done` never fires and the panel spinner spins forever (Esc only
re-sends cancel). The API path breaks immediately for comparison.
**Fix:** race the future against a timeout on cancel; if it doesn't stop, emit `acp:done{cancelled}` and tear the
session down.

### [x] 10. `menu_action` lets the AI UI put the MCP token on the clipboard `[v]` · **S–M**
**Done 2026-11-18, written but not yet built or run.** The item is now "HTTP Endpoint and Token…" (id `ai.http`,
both menus): it opens a setup screen (`Step::Http`) showing the address and the token file, with a Copy button that
calls the setup-page-only op `copy_http`, so the token never reaches any page's JS. No id allow-list: the title bar
legitimately sends every id `run_menu_action` handles, and unknown ids already do nothing; the remaining
page-reachable actions hand out no secret (`ai.copy_claude`/`ai.copy_json` carry only the bridge path).

**Where:** `commands.rs:124` (`menu_action` reachable from the main webview, forwards any id); `ai.copy_http` →
clipboard token in `lib.rs:154`.
**Why:** the AI UI can invoke `menu_action('ai.copy_http')` with no user gesture → HTTP MCP **bearer token** on the
clipboard (harvestable by any clipboard reader). `ui.reset`/`file.quit`/`ui.restore:<id>` are reachable too.
**Fix:** don't expose secret-copying through a page-reachable command (surface the token on a setup screen the
user copies manually), and/or allow-list the ids the title bar actually needs.

---

## P3 — Low / hardening (quick; do alongside)

### [x] 11. `mcp-token` written world-readable `[v]` · **S**
**Done 2026-11-18, written but not yet built or run.** New `config::write_private` (temp file created with mode 0600
via `OpenOptionsExt`, then renamed, so it is never briefly readable; the old `secrets.toml` path chmod-ed after
writing). Used for the token and for `secrets.toml`; an existing token file readable by others is tightened when
read. Windows: no ACL code (would need a new crate); files in the default home inherit the profile's owner-only ACL.
A custom `MALLEABLE_NOTES_HOME` on a shared folder would not get that.

`secrets.toml` gets `0600` (`ai/mod.rs:258`) but the token is a plain `std::fs::write` (`config.rs:301`). Write it
with the same restricted perms / Windows ACL (reuse `write_atomic`).

### [ ] 12. SSE tool-call index overflow `[v]` · **S**
`chat.rs:205` (`c["index"].as_u64() as usize`) then `chat.rs:217` (`k + 1`) can overflow on a gateway sending
`index: u64::MAX` (debug panic / release corruption). Use `saturating_add` and clamp `index` to the dense range.
**Verify:** unit test feeding `index: u64::MAX` doesn't panic/corrupt.

### [ ] 13. Malformed `config.toml` kills startup silently `[v]` · **S–M**
A TOML syntax/type error exits(1) to stderr only (`config.rs:270`, `lib.rs:218`) — invisible to a GUI user who
hand-edited it (the docs invite editing). Fall back to defaults (back up the bad file) and surface a notice.
**Verify:** unit test — a malformed file loads defaults instead of erroring.

### [ ] 14. Auto-approval trusts agent-reported tool identity `[a]` · **M** (defense-in-depth)
`is_own_tool` reads `_meta.claudeCode.toolName` from the agent (`acp/mod.rs:467,648`); a *dishonest adapter* could
stamp a Bash call as an app tool to skip the prompt. Requires a malicious adapter (already user-privileged), so:
**note it, prefer deriving ownership from our own MCP registration. Keep `auto_approve_app_tools` default `true`
(deliberate UX) — don't flip it.**

### [ ] 15. `report_ui_error` writes the whole log file synchronously per duplicate error `[v]` · **S**
`reload.rs:147` rewrites the log on every duplicate, on the async runtime — a UI stuck erroring in a loop spams
synchronous writes. Throttle or offload the write.

### [ ] Minor (opportunistic)
- `openModelPane` doesn't `closeSettings()` first (`shell/command-bar.js`) — latent only (composer is `inert`
  while settings is open), but add it to mirror `openSettings`. · **S**
- `data_inspect_shape` shares meta enum values by default (`mcp.share_enum_values=true`) — consider default-off.
- HTTP MCP has no explicit request body-size limit (`mcp/http.rs`) — add one.

---

## Suggested order
1. Quick wins: #11, #12, #8, #15, `openModelPane` guard.
2. Security/leaks: #1, #4, #10, #3.
3. Performance: #2, #5, #6, #7.
4. Robustness: #9, #13, #14.
