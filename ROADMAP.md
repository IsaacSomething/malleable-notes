# Roadmap

When something is done, tick its box and strike it through.

## Notes

- [x] ~~**Trash and note history.** Deleting and overwriting a note can be taken back, in the core, where the interface the AI writes can't erase them.~~
- [x] ~~**Images and other attachments** in notes.~~
- [x] ~~**Restore a backup from inside the app.** Today it means quitting and swapping files by hand.~~
- [x] ~~**Import.** Notes can be exported, but nothing can be brought in, not even an export.~~

## Before other people use it

From a read-only diagnostic on 8 December 2026. The code behind each item was re-read unless it says
*reported*. Nothing had been built, run or reproduced.

Close, but not ready to hand out: two security holes, a few ways to lose work, and no license,
installer or logs.

The default interface is copied out once. Since E7, a newer default's changes are merged into it at the
next start, and what clashes with the AI's changes is left to the AI. **B1, B2 and B4 must be in before the
first release.** Your own interface gets `default-ui/` fixes the same way, the first time a rebuilt app starts.

**Don't make the repository public before A1 and A2 are fixed:** this file describes both holes.

**How to work through the list:** one item at a time, starting with 0.1. For each, say what will change;
for a bug, write a test that shows it first; fix it; run the tests; tick it and strike it through with a
one-line note; commit that item alone (never push); then stop and wait.

### 0. Starting point

- [x] ~~**0.1** Build, clippy, `cargo test`, then `npm run build:app` and `npm test` in `e2e/`. Use a separate target folder if the app is running.~~ Done: at `c668a57` all 294 Rust and 97 end-to-end tests passed; clippy had warnings only.
- [x] ~~**0.2** Commit the uncommitted work (38 files), so the fixes can be told apart.~~ Done: the working tree was clean at `c668a57`.

### A. Security

- [x] ~~**A1. An AI can plant a program that runs outside the sandbox.** High. Command-line agents start inside the interface folder. The app's file tool accepts any extension, including `.cmd` and `.bat`, and is approved without asking. Windows looks in that folder first, so a planted `node.cmd` can run in place of Node when an npm-installed agent (Gemini CLI, a custom one) starts. Fix: set `NoDefaultCurrentDirectoryInExePath=1` for the agent (`process.rs`) and refuse Windows program and script extensions, not `.js` (`jail.rs`). Test in `e2e/tests/agent-process.spec.ts`.~~ Done: the variable is set; the write tools already refused those extensions (so `jail.rs` is unchanged) and now also refuse files starting with `#!`.
- [x] ~~**A2. The setup screen's permission is judged by what is showing now, not by who asked.** High if the timing can be won. The interface can open a setup screen and fire setup calls at the same moment; those can erase notes or set the program run as the AI. Fix: a random token in the setup page's address, required by `setup_call` (`onboarding.rs`).~~ Done: the timing could be won (5 of 5 tries); `setup_call` now wants the key from the page's address, and only that address loads (`e2e/tests/setup-key.spec.ts`).
- [x] ~~**A3. The "read your notes?" card names the panel's AI even when an outside tool asked.** It can say Ollama, and Allow permits every AI. Pass the real caller to the card (`acp/mod.rs:260`).~~ Done: the card names who asked, says Allow is for every AI, and sends nothing to the panel's AI when an outside tool asked.
- [x] ~~**A4. The tool permission card cuts input at 1,200 characters without saying so.** Show it all in a scrolling box (`command-bar.js:873`).~~ Done: all of it is shown, and the card says when there is more to scroll to.
- [x] ~~**A5. Small.** Block `AGENTS.override.md` like the other agent files. *Reported:* the interface can run any menu action unasked (export in a loop, quit), and agent error text with local paths reaches it through `appStatus`.~~ Done: the file is blocked, Export only writes from a button on its own screen, opening a folder is rate-limited, and the interface is told of an AI error without its text. Closing the app is still possible (see *Things to fix or try*).

### B. Losing work

- [x] ~~**B1. A save that fails is thrown away when you switch notes** (title over 2,000 characters, full disk, note over 5 MB). Block switching while unsaved and cap the title (`notes.js`).~~ Done: the note stays open, with the reason shown, until it saves; the title box stops at 2,000 characters; saving moved to `save.js` (`e2e/tests/saving.spec.ts`).
- [x] ~~**B2. The last words are lost on reload or close.** The save waits for a 400 ms pause, so continuous typing is never saved, and nothing saves on quit. Save at least every 2 seconds and on `pagehide`; test Quit, Alt+F4 and reload.~~ Done: saved every 2 s and on `pagehide`. The page's own `pagehide` only got through on reload, so the core now sends one before closing or showing a screen (`leaving.rs`). Quit, Alt+F4, the title bar's X and reload tried.
- [x] ~~**B3. Ctrl+Shift+Z removes the undone version from every list,** though About says Restore Version brings any back. Keep a reference to what undo removed, list it under View All Changes, and ignore key repeat (`snapshot.rs`).~~ Done: what undo removes is kept under `refs/undone/` and listed under View All Changes, marked *undone*; a held key undoes once (`e2e/tests/undo.spec.ts`). Versions undone before this are not brought back.
- [x] ~~**B4. Only the newest 1,000 notes are listed,** while import allows 5,000.~~ Done: the list loads every note, a thousand at a time, and draws rows as you scroll (all 5,000 at once stalled each save by 200 ms); the status bar shows the real count.
- [x] ~~**B5. Saved API keys can be overwritten with nothing** (typo in `secrets.toml` at startup, fixed, then any setting changed before a restart). Merge with the file (`ai/mod.rs:700`).~~ Done: what is written to `secrets.toml` is merged with what it holds; removing an AI or Start Over still removes its key.
- [x] ~~**B6. Start Over can erase the notes but keep every backup** if removing an attached file fails first. Remove the backups regardless (`onboarding.rs:521`).~~ Done: once the notes are erased, every removal is tried, backups included, and the screen says if a file was left (test on Windows only).
- [x] ~~**B7.** *Reported:* a leftover `ui/.git/index.lock` disables Revert, Restore and Reset. Clear it at startup.~~ Done: confirmed (all three failed with the lock there); leftover `*.lock` files in `ui/.git` are removed at startup.
- [x] ~~**B8. Low.** For notes of several megabytes, the 20 MB history cap can delete earlier days.~~ Done: over the 20 MB, the first copy of each of the last 7 days that have one now stays (a 5 MB note can keep about 55 MB).

### C. Things that fail without a word

- [x] ~~**C1. A startup failure shows nothing in a release build.** Show a message box (`rfd` is already a dependency) and write a log file. Logs only go to the console today, which the release build doesn't have, so a user has nothing to send.~~ Done: a message box names the reason and the log, `app.log` in the data folder (`applog.rs`, `e2e/tests/start-failure.spec.ts`).
- [x] ~~**C2. A failed Export, Revert or Restore is silent.** Reuse the `Step::Problem` screen.~~ Done: a failed undo or restore opens the problem screen; Export already said so on its own screen (`e2e/tests/failures.spec.ts`).
- [x] ~~**C3. An answered "Allow" card stops the next one appearing** until New session (`command-bar.js:643`, and line 677).~~ Done: an answered card no longer counts as the open one, for both cards, and Allow on the change card ends its 5-second wait.
- [x] ~~**C4. The automatic follow-up after Allow wipes a half-typed message** and sends your pasted images with it.~~ Done: a message the app sends itself takes nothing from the text box.
- [x] ~~**C5. "Remove" deletes an AI and its key on one click,** and Connect then Cancel still switches to that AI.~~ Done: Remove takes a second click, and Cancel, Back or Close during the connection test connects nothing (`e2e/tests/ai-settings.spec.ts`).

### D. Dependencies and instructions

- [ ] **D1.** `cargo audit` (data from 27 November) flags `url` 2.5.8 and `cookie` 0.18.2, and a withdrawn `pin-project-lite`. Update all three and re-run with fresh data.
- [ ] **D2.** `guidelines.md`: its example puts a kanban in the overlay slot, which its own rules forbid. Also fix the slot count (4, not 3) and the button size.
- [ ] **D3. Wording:** "command bar" in onboarding, two lines in `FEATURES.md`, LM Studio suggesting `ollama pull`.
- [ ] **D4. Tests still missing** after the above: connecting an AI through the form.

### E. Release

- [x] ~~**E1. License.** There isn't one, so others have no clear right to use or change the code. Your choice; MIT or Apache-2.0 allow reuse.~~ Done: GPL-3.0-or-later, in `LICENSE` (it was MIT until 10 December 2026).
- [x] ~~**E2. Say it is Windows only at first.** macOS and Linux have never run, including the network block.~~ Done: the README's install steps and the release notes say so.
- [x] ~~**E3. Stamp the default interface's version into each installation,** so a later release knows what a user started from. Today later improvements don't reach existing users unless they reset and lose their changes.~~ Done: `ui/.default-ui.json`, kept with each version (`paths.rs`). Read at start since E7.
- [ ] **E4. Build a new installer and try it on a clean Windows account.** The one in `target/release` is from 15 November; don't publish it. The README asks users to install Rust and build the app. Unsigned, Windows will warn people. *So far:* new installer built and the README now points to it; installed, used, updated and uninstalled on your own account with a fresh data folder; needs no Visual C++ runtime. Rebuilt on 9 December with G1 and G2 fixed and Start Over able to forget the interface history; the 8 December build installed, started and uninstalled. **Left:** a clean account, the SmartScreen warning on a downloaded copy, and uploading it.
- [ ] **E5. Automated tests and installer on GitHub.** Also a cheap way to find out whether the app builds on macOS and Linux. Don't require `cargo fmt`: it would change 837 places.
- [x] ~~**E6. Version number, release notes, README screenshot, and commit `.claude/CLAUDE.md`** (ignored by git today). A version number lets a bug report say which build it is about, and a screenshot or short clip makes the app easier to believe.~~ Done: 0.1.0, now set in `Cargo.toml` alone; `RELEASE_NOTES.md`; `docs/screenshot.png`; CLAUDE.md is committed.
- [x] ~~**E7. Bring a newer default's fixes into an interface the AI has changed.** Without it, a user who updates keeps the old screens, or resets and loses what the AI built.~~ Done (19 December): at start, a three-way merge from the default the interface started from, as one version that can be undone; what clashes is described in `UPDATE.md` and the AI panel opens with a request to bring it in (`snapshot/update.rs`, `e2e/tests/default-update.spec.ts`). Not yet tried on a real release-to-release update.

### F. By hand, with the real thing

- [ ] **F1.** An Ollama cloud model, Codex and Gemini CLI.
- [ ] **F2.** A desktop notification, and the Open button on a web link.
- [ ] **F3.** Drag a file in from Explorer, paste a real screenshot, and open a file from the card. The tests stand in for all three.

### G. Found trying the installer

- [x] ~~**G1. A local AI can forget what you asked, partway through a change.** Seen with `qwen3.5:9b` on "Put a Pomodoro timer in the header": it ended by saying it had no request. The prod sent to a stalled model is stored as a `user` message (`ai/chat.rs:689`), so once the history is over its budget, `trim_history` drops the real request as an older one.~~ Done: the prod no longer counts as a new request. Reproduced in a unit test first; not tried again with `qwen3.5:9b`.
- [x] ~~**G2. The note spills sideways with the AI panel open** in a window narrower than about 1,130 px, such as one snapped to half the screen. Before the first release: later default fixes don't reach installed copies.~~ Done: `min-width: 0` alone was not enough at half a screen, so the note list narrows too (`e2e/tests/editor.spec.ts`).

## Things to fix or try

- [x] ~~**A screen can bounce back to the notes.** If the interface reloads just as one of the app's own screens opens, the reload can win. Seen once in the end-to-end tests.~~
- [ ] **The interface can still close the app,** since the window buttons are page code. One that did so as it loaded would leave nothing to click. A way to start without the interface (a held key, say) would cover that, and a page that freezes too.
- [ ] **macOS and Linux.** Run the app there. The block that keeps the interface off the internet has never been run on either, and programs started by a command-line AI can outlive the app.
- [ ] **API keys in the system's key store** instead of a plain text file.
- [ ] **Remove one attached file for good.** Taking it out of a note leaves it on disk until the note is removed.
- [ ] **A "check for updates" link in About,** once there is somewhere to check.

## Left out on purpose

Each of these is one request to the AI away, or not worth its weight yet: tags, folders, sync, accounts, a settings screen and automatic updates.
