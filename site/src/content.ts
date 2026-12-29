// The site's words. The page (shell.ts), the structured data and the files for AI assistants
// (seo/plugin.ts) are all made from these, so change a fact here and nowhere else.
// Strings may hold <kbd>, <strong> and <a>; nothing here may touch the DOM, since the build imports it.

export const NAME = "Malleable Notes";
export const REPO_URL = "https://github.com/IsaacSomething/malleable-notes";
/** The Windows installer of the newest GitHub release. Each release needs a file of exactly this name;
 *  .github/workflows/site.yml looks for it before it publishes the site. */
export const DOWNLOAD_URL = `${REPO_URL}/releases/latest/download/Malleable-Notes-setup.exe`;
/** What changed in each version. */
export const RELEASE_NOTES_URL = `${REPO_URL}/blob/main/RELEASE_NOTES.md`;

export const TAGLINE = "A note app you can reshape by asking.";
/** The words that take turns at the end of the headline. The first is the one in TAGLINE. */
export const TAGLINE_ENDINGS = [
  "asking",
  "prompting",
  "questioning",
  "describing",
  "chatting",
];
/** Browser tab and search result headline. Search engines cut it at about 60 characters. */
export const TITLE = `${NAME}: a note app you can reshape by asking`;
/** Search result text. Search engines cut it at about 155 characters. */
export const DESCRIPTION =
  "A local-first note app whose interface is rewritten by your own AI. Every change can be undone, and your notes stay on your computer.";

export const LEAD =
  "Write notes as usual. When you want it to work differently, tell your AI: a board for your tasks, a timer, a calmer look. The app changes while you watch, and one keypress puts it back.";

export const PAGES = [
  { id: "reshape", title: "Reshape by asking", snippet: "Try it on this page" },
  {
    id: "versions",
    title: "Every change is a version",
    snippet: "Undo, restore, reset",
  },
  {
    id: "ai",
    title: "Bring your own AI",
    snippet: "Local, coding agent or API key",
  },
  { id: "themes", title: "Three themes", snippet: "Light, Dark and Reading" },
  {
    id: "notes",
    title: "Your notes stay yours",
    snippet: "Backups, Trash, history, export",
  },
  { id: "build", title: "Download or build it", snippet: "Windows installer, or from source" },
  {
    id: "questions",
    title: "Common questions",
    snippet: "Download, offline, privacy",
  },
];

/** The requests listed under the sample note. */
export const OFFERS = [
  "Add a Kanban board for my tasks",
  "Make it look like Winamp from the nineties",
  "Put a Pomodoro timer in the header",
  "What did I write about the garage?",
];

export type Column = "todo" | "doing" | "done";

/** The sample note's tasks. */
export const TASKS: [text: string, column: Column][] = [
  ["Measure the left wall", "done"],
  ["Buy shelving brackets", "doing"],
  ["Sell the old bike", "todo"],
  ["Sort the paint tins", "todo"],
  ["Fix the door seal", "todo"],
  ["Book the tip run", "doing"],
];

export const VERSIONS =
  "One request is one step back. <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>Z</kbd> undoes the last change, the UI menu restores any earlier one, and the original interface is always there. The menus belong to the app, not to the part your AI edits, so they work even when a change breaks the screen.";

export const AI_INTRO =
  "The app does not come with an AI. Connect the one you already use, and switch whenever you like.";

export const AI_OPTIONS: {
  title: string;
  badge: string;
  detail: string;
  local?: boolean;
}[] = [
  {
    title: "Ollama or LM Studio",
    badge: "runs on your computer",
    detail: "Free to run, and with a local model nothing leaves your machine.",
    local: true,
  },
  {
    title: "Claude Code, Gemini CLI or Codex",
    badge: "coding agent",
    detail:
      "Already installed? One click. The app drives it from the side panel.",
  },
  {
    title: "OpenAI, Anthropic, Google Gemini, OpenRouter, Groq",
    badge: "your API key",
    detail:
      "Or any other service that speaks the OpenAI chat format. The service may charge you for use.",
  },
  {
    title: "Claude Desktop, Cursor and others",
    badge: "over MCP",
    detail:
      "Let a tool outside the app change it through the same sandboxed, versioned tools.",
  },
];

export const AI_NOTE =
  "By default an AI on your computer may read your notes to answer you. Any other AI asks first.";

export const THEMES_INTRO =
  "When your AI restyles the app it is told to cover all three.";

export const THEME_CHOICES = [
  ["light", "Light", "White page, black ink."],
  ["dark", "Dark", "A soft grey that sits quietly at night."],
  ["reading", "Reading", "Warm paper and a serif face for long notes."],
] as const;

export const NOTES_INTRO =
  "Search and pin your notes. Paste a screenshot or drop a file into one. Whatever your AI does to the interface, the core of the app looks after what you wrote.";

export const FACTS: [name: string, detail: string][] = [
  ["Storage", "A database on your computer. There is no account."],
  ["Backups", "One for each day, with the last seven kept."],
  ["Trash", "Deleted notes wait there until you empty it."],
  ["History", "Earlier versions of a note, ready to bring back."],
  [
    "Export",
    "A Markdown file per note, your attachments, and everything as JSON.",
  ],
  [
    "Internet",
    "Screens your AI builds are blocked from reaching it. Tested on Windows only so far.",
  ],
];

export const DOWNLOAD_INTRO =
  "Download the installer, run it, and you have the app. It installs for your account only and needs no administrator password. Your notes and the changes your AI made stay when you update or uninstall.";

export const DOWNLOAD_NOTE = `The installer is not signed yet, so Windows may say "Windows protected your PC". If you got the file from this page, choose <strong>More info</strong>, then <strong>Run anyway</strong>. <a href="${RELEASE_NOTES_URL}" rel="noopener">Release notes</a>.`;

export const BUILD_INTRO =
  'Prefer to build it yourself, or not on Windows? You need <a href="https://rustup.rs" rel="noopener">Rust</a> 1.90 or newer; Windows also needs WebView2, which Windows 11 already has.';

export const BUILD_COMMANDS = `git clone ${REPO_URL}.git
cd malleable-notes
cargo build
cargo run -p malleable-notes`;

export const BUILD_NOTE =
  "Developed on Windows. Linux is less tested, and macOS (14 or newer) is best-effort: I don't live in that walled garden. The first build takes a while.";

export const KEYS: [keys: string[], does: string][] = [
  [["Ctrl", "K"], "Open or close the AI panel"],
  [["Ctrl", "N"], "New note"],
  [["Ctrl", "Shift", "Z"], "Undo the last change to the app"],
  [["F5"], "Reload the screen"],
];

export const QUESTIONS: [question: string, answer: string][] = [
  [
    `What is ${NAME}?`,
    "A note app that runs on your computer and whose screens your own AI can rewrite while you use it. Ask for a task board, a timer or a different look, and undo it if you do not like it.",
  ],
  [
    "Is there a download?",
    `Yes, for Windows: an installer from the <a href="${DOWNLOAD_URL}">download link</a> on this page. It is not signed yet, so Windows may warn you before it runs. For macOS or Linux you build it from the source code with Rust 1.90 or newer.`,
  ],
  [
    "Which AI models work with it?",
    "Local models through Ollama or LM Studio; Claude Code, Gemini CLI or Codex; and online services such as OpenAI, Anthropic, Google Gemini, OpenRouter and Groq with your own API key.",
  ],
  [
    "Does it work offline?",
    "Writing and searching notes needs no internet connection. To change the app without one, connect a model that runs on your computer.",
  ],
  [
    "Can the AI read my notes?",
    "By default an AI on your computer can read them to answer you, and any other AI asks first. You can change this, or refuse them all. The setting is not a locked door: an AI that may change the app writes code that runs next to your notes, so connect one you trust.",
  ],
  [
    "What if a change breaks the app?",
    "Undo it from the keyboard or the UI menu, which the AI does not edit. Reset to Default UI brings back the original app. Neither touches your notes.",
  ],
  [
    "Which computers does it run on?",
    "It is developed on Windows. It is meant to work on macOS 14 or newer and on Linux, which are less tested.",
  ],
  [
    "Can I get my notes out?",
    "Yes. Export Notes writes a Markdown file for each note, your attachments, and everything as JSON.",
  ],
];
