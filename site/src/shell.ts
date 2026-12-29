// The page's markup. The build writes it into index.html (seo/plugin.ts), so crawlers that run
// no JavaScript, which includes most AI assistants', read the same page a visitor sees.
// main.ts brings it to life. Nothing here may touch the DOM.
//
// data-nosnippet marks the demonstration and the window's furniture, which a search result or
// an answer should not quote as if they said something about the app.
import * as text from './content.ts';
import { DOWNLOAD_URL, NAME, PAGES, REPO_URL } from './content.ts';

// 'winamp' is only ever put on by the demonstration, so no menu or picker offers it.
export type Theme = 'system' | 'light' | 'dark' | 'reading' | 'winamp';
const THEMES: [Theme, string][] = [
  ['light', 'Light'],
  ['dark', 'Dark'],
  ['reading', 'Reading'],
  ['system', 'Follow System'],
];

// The app's logo, with each line as its own path so it can be drawn stroke by stroke.
const LOGO = `<svg class="logo" viewBox="0 0 16 16" aria-hidden="true">
  <path d="M3 1.8h7.4L13 4.4v9.8H3z"/><path d="M5.2 7.2h5.6"/><path d="M5.2 9.4h5.6"/><path d="M5.2 11.6h3.4"/>
</svg>`;

const menu = (label: string, items: string) => `
  <div class="menu">
    <button class="top" aria-haspopup="true" aria-expanded="false">${label}</button>
    <div class="drop" hidden data-nosnippet>${items}</div>
  </div>`;

const pageHead = (id: string, label: string, title: string) => `
  <hr class="rule">
  <p class="label" data-reveal>${label}</p>
  <h2 id="${id}-title" data-reveal>${title}</h2>`;

const row = (title: string, badge: string, detail: string, ok = false) => `
  <div class="entry" data-reveal>
    <h3>${title} <span class="badge${ok ? ' ok' : ''}">${badge}</span></h3>
    <p>${detail}</p>
  </div>`;

const swatch = (theme: Theme, name: string, description: string) => `
  <button class="choice" data-theme-choice="${theme}" data-reveal aria-pressed="false">
    <span class="swatch s-${theme}" aria-hidden="true">
      <span class="side"><b></b><i></i><i class="short"></i><i></i></span>
      <span class="body"><b></b><i></i><i></i><i class="short"></i></span>
    </span>
    <span class="name">${name}</span>
    <span class="desc">${description}</span>
  </button>`;

const keys = (names: string[]) => names.map((key) => `<kbd>${key}</kbd>`).join(' ');

export const SHELL = `
<aside class="dock" aria-label="AI panel (demonstration)">
  <div class="dock-inner" data-nosnippet>
    <header class="dock-head">
      <span class="dot" data-dot></span>
      <span data-ai-status>Demo AI · ready</span>
      <span class="grow"></span>
      <button class="link" data-act="panel-close">Close</button>
    </header>
    <div class="log" aria-live="polite"></div>
    <form class="composer">
      <textarea rows="2" aria-label="Request for the demo AI" placeholder="Ask about your notes, or describe a change…" spellcheck="false"></textarea>
      <div class="composer-row">
        <button type="button" class="link" data-act="new-session">New session</button>
        <span class="grow"></span>
        <button class="send">Send</button>
      </div>
    </form>
  </div>
</aside>

<div class="frame">
  <header class="titlebar">
    <a class="brand" href="#reshape" data-go="reshape" aria-label="${NAME}">${LOGO}</a>
    <nav class="menus" aria-label="Menus">
      ${menu('Notes', PAGES.map((p) => `<button class="item" data-go="${p.id}">${p.title}</button>`).join(''))}
      ${menu('Theme', THEMES.map(([id, label]) => `<button class="item" data-theme-choice="${id}">${label}<span class="key"></span></button>`).join(''))}
      ${menu(
        'AI',
        `<button class="item" data-act="panel-toggle">AI Panel<span class="key">Ctrl K</span></button><hr>` +
          text.OFFERS.map((ask) => `<button class="item" data-ask="${ask}">${ask}</button>`).join(''),
      )}
      <a class="top" href="${REPO_URL}" rel="noopener">Source</a>
    </nav>
    <span class="title" data-nosnippet>${NAME}</span>
    <div class="titlebar-end">
      <span class="timer" hidden>
        <span class="time">25:00</span>
        <button class="link" data-act="timer">Start</button>
      </span>
      <a class="primary" href="${DOWNLOAD_URL}">Download</a>
    </div>
  </header>

  <div class="workspace">
    <aside class="sidebar">
      <label class="search">
        <svg viewBox="0 0 20 20" aria-hidden="true"><circle cx="9" cy="9" r="6"/><path d="m14 14 4 4"/></svg>
        <input type="search" placeholder="Search" aria-label="Search this site">
      </label>
      <nav class="rows" aria-label="Pages">
        <span class="marker" aria-hidden="true"></span>
        ${PAGES.map(
          (p, i) => `
          <a class="row" href="#${p.id}" data-go="${p.id}">
            <span class="row-title">${p.title}${i === 0 ? '<span class="pin" title="Pinned"></span>' : ''}</span>
            <span class="row-snippet">${p.snippet}</span>
          </a>`,
        ).join('')}
      </nav>
      <p class="list-empty" hidden>No matching notes</p>
    </aside>

    <main class="editor" tabindex="-1">
      <div class="column">

        <section class="page hero" id="reshape">
          <p class="label" data-intro>A local-first note app</p>
          <h1>${text.TAGLINE}</h1>
          <p class="lead" data-intro>${text.LEAD}</p>
          <div class="actions" data-intro>
            <a class="primary big" href="${DOWNLOAD_URL}">Download for Windows</a>
            <button class="link" data-go="build">Build it from source</button>
            <button class="link" data-act="panel-focus">Ask it something</button>
          </div>

          <figure class="stage" data-intro>
            <div class="stage-bar" data-nosnippet>
              <span class="stage-title">Garage weekend</span>
              <span class="spectrum" aria-hidden="true">${'<i></i>'.repeat(28)}</span>
              <span class="stage-state">Saved</span>
            </div>
            <div class="sheet" data-nosnippet>
              <p class="sheet-text"><mark>Shelving goes on the left wall.</mark> <mark>It is 2.4 m across, not 3.</mark> Do the paint last so the dust has settled.</p>
              <ul class="checklist">${text.TASKS.map(
                ([task, column]) => `<li class="task ${column}"><span class="mark"></span><span class="task-text">${task}</span></li>`,
              ).join('')}</ul>
              <div class="board"></div>
              <p class="board-hint fine">
                <span class="with-mouse">Drag a card to move it, click it to edit. Arrow keys move the focused one.</span>
                <span class="with-touch">Hold a card to drag it, tap it to edit.</span>
                Undo the board and your tasks stay as you left them.
              </p>
              <p class="sr-only" aria-live="polite"></p>
            </div>
          </figure>
          <div class="asks" data-intro data-nosnippet>
            <p class="label">Try one on this page</p>
            ${text.OFFERS.map((ask) => `<button class="ask" data-ask="${ask}">${ask}</button>`).join('')}
            <p class="fine">A scripted demonstration. No AI runs on this website. Actual app theme may vary based on the model being used.</p>
            <noscript><p class="fine">The demonstration needs JavaScript. The rest of the page does not.</p></noscript>
          </div>
        </section>

        <section class="page" id="versions" aria-labelledby="versions-title">
          ${pageHead('versions', 'Undo', 'Every change is a version')}
          <p data-reveal>${text.VERSIONS}</p>
          <div data-nosnippet>
            <p class="label spaced" data-reveal>All changes on this page</p>
            <ol class="history" data-reveal></ol>
          </div>
        </section>

        <section class="page" id="ai" aria-labelledby="ai-title">
          ${pageHead('ai', 'Connections', 'Bring your own AI')}
          <p data-reveal>${text.AI_INTRO}</p>
          <div class="entries">
            ${text.AI_OPTIONS.map((o) => row(o.title, o.badge, o.detail, o.local)).join('')}
          </div>
          <p class="note" data-reveal>${text.AI_NOTE}</p>
        </section>

        <section class="page" id="themes" aria-labelledby="themes-title">
          ${pageHead('themes', 'Appearance', 'Three themes, all yours to change')}
          <p data-reveal>Pick one now; this page follows. ${text.THEMES_INTRO}</p>
          <div class="choices">
            ${text.THEME_CHOICES.map(([id, name, description]) => swatch(id, name, description)).join('')}
          </div>
        </section>

        <section class="page" id="notes" aria-labelledby="notes-title">
          ${pageHead('notes', 'Safety', 'Your notes stay yours')}
          <p data-reveal>${text.NOTES_INTRO}</p>
          <table class="facts" data-reveal>
            <tbody>
              ${text.FACTS.map(([name, detail]) => `<tr><th scope="row">${name}</th><td>${detail}</td></tr>`).join('')}
            </tbody>
          </table>
        </section>

        <section class="page" id="build" aria-labelledby="build-title">
          ${pageHead('build', 'Get it', 'Download or build it')}
          <p data-reveal>${text.DOWNLOAD_INTRO}</p>
          <p class="actions" data-reveal><a class="primary big" href="${DOWNLOAD_URL}">Download for Windows</a></p>
          <p class="fine" data-reveal>${text.DOWNLOAD_NOTE}</p>
          <h3 class="subhead" data-reveal>Build it from source</h3>
          <p data-reveal>${text.BUILD_INTRO}</p>
          <div class="code" data-reveal>
            <button class="link" data-act="copy">Copy</button>
            <pre><code>${text.BUILD_COMMANDS}</code></pre>
          </div>
          <p class="fine" data-reveal>${text.BUILD_NOTE}</p>
          <table class="facts keys" data-reveal>
            <tbody>
              ${text.KEYS.map(([names, does]) => `<tr><th scope="row">${keys(names)}</th><td>${does}</td></tr>`).join('')}
            </tbody>
          </table>
        </section>

        <section class="page" id="questions" aria-labelledby="questions-title">
          ${pageHead('questions', 'Questions', 'Common questions')}
          <div class="entries">
            ${text.QUESTIONS.map(
              ([question, answer]) => `<div class="entry" data-reveal><h3>${question}</h3><p>${answer}</p></div>`,
            ).join('')}
          </div>
        </section>

        <footer class="colophon">
          ${LOGO}
          <p><strong>${NAME}</strong><br>${text.TAGLINE}</p>
        </footer>
      </div>
    </main>
  </div>

  <footer class="statusbar">
    <button class="sb-item sb-ai" data-act="panel-toggle" title="Open or close the AI panel (Ctrl+K)">
      <span class="dot" data-dot></span><span data-ai-status>Demo AI · ready</span>
    </button>
    <span class="sb-item sb-change" hidden>
      <span class="sb-clip"></span>
      <button class="link" data-act="undo" title="Undo this change (Ctrl+Shift+Z)">Undo</button>
    </span>
    <span class="grow"></span>
    <span class="sb-item sb-words"></span>
    <span class="sb-item sb-count">${PAGES.length} notes</span>
  </footer>
</div>`;
