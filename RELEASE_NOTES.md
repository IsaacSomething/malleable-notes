# Release notes

## 0.1.0

The first release, for Windows.

Malleable Notes is a note app you can reshape by asking your own AI. Your notes stay on your computer
and there is no account.

### What's in it

- **Notes** with search, pictures and attached files.
- **Change the app by asking.** Press Ctrl+K and describe what you want. Connect Ollama, LM Studio,
  Claude Code, Gemini CLI, Codex, or an online service with your own API key.
- **Undo any change** the AI made to the app. The menus keep working even if a change breaks the screen.
- **Ask about your notes.** An AI that isn't running on your computer asks before it reads them.
- **Safety net:** Trash, earlier versions of each note, daily backups, export and import.

### Installing

See [Install](README.md#install). The installer isn't signed yet, so Windows may warn you about it.

### Known limits

- Windows only. macOS and Linux haven't been tried.
- Not yet tried with Gemini CLI, Codex or Ollama's cloud models.
- Reminders appear only while the app is open.
- API keys are saved as plain text on your computer.
- The app doesn't check for updates.
- A later release's improvements to the starting screens won't reach an app you already have, unless
  you use **UI → Reset to Default UI**, which sets your changes aside.

### Reporting a problem

Say which version you have (**Help → About**). If you can, attach `app.log` from the app's folder
(**File → Open Data Folder**). The app doesn't write your notes into it, but it does name folders on
your computer, so look it over before you share it.
