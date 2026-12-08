# Roadmap

When something is done, tick its box and strike it through.

## Notes

- [x] ~~**Trash and note history.** Deleting and overwriting a note can be taken back, in the core, where the interface the AI writes can't erase them.~~
- [x] ~~**Images and other attachments** in notes.~~
- [x] ~~**Restore a backup from inside the app.** Today it means quitting and swapping files by hand.~~
- [x] ~~**Import.** Notes can be exported, but nothing can be brought in, not even an export.~~

## Before other people use it

- [ ] **License.** There isn't one, so others have no clear right to use or change the code.
- [ ] **Download.** The README asks users to install Rust and build the app. There is no published installer and no code signing, so expect Windows to warn people.
- [ ] **Logs.** They only go to the console, which the release build doesn't have. When something fails, a user has nothing to send.
- [ ] **Updates to the interface.** The default interface is copied out on first run, so later improvements don't reach existing users unless they reset and lose their changes.
- [ ] **Automated builds.** There are none. They are also a cheap way to find out whether the app builds on macOS and Linux.
- [ ] **A screenshot or short clip in the README.** "A note app you can reshape by asking" is easier to believe when seen.
- [ ] **Version numbers and release notes,** so a bug report can say which build it is about.
- [ ] **A "check for updates" link in About,** once there is somewhere to check.
- [ ] **Commit the developer notes.** `.claude/` is ignored by git, so `.claude/CLAUDE.md` exists on one computer only.

## Things to fix or try

- [x] ~~**A screen can bounce back to the notes.** If the interface reloads just as one of the app's own screens opens, the reload can win. Seen once in the end-to-end tests.~~
- [ ] **Closing the app mid-sentence.** The default interface saves a moment after typing stops, and nothing saves on quit. Check that the last words survive.
- [ ] **macOS and Linux.** Run the app there. The block that keeps the interface off the internet has never been run on either, and programs started by a command-line AI can outlive the app.
- [ ] **Try with the real thing:** an Ollama cloud model, Codex, Gemini CLI, a desktop notification, and the Open button on a web link.
- [ ] **API keys in the system's key store** instead of a plain text file.
- [ ] **Attachments by hand:** drag a file in from Explorer, paste a real screenshot, and open a file from the
  card. The tests stand in for all three.
- [ ] **Remove one attached file for good.** Taking it out of a note leaves it on disk until the note is removed.

## Left out on purpose

Each of these is one request to the AI away, or not worth its weight yet: tags, folders, sync, accounts, a settings screen and automatic updates.
