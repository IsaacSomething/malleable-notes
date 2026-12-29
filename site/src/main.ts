// Malleable Notes: the website, laid out like the app it describes.
//
// Title bar with menus, an AI panel docked on the left, a note list that is the site's
// navigation, the editor column that holds the pages, and a status bar. The AI panel is a
// scripted demonstration: it changes this page the way the real app changes itself, and
// every change can be undone. Colours and type are in style.css.
import { animate, stagger, svg, utils } from 'animejs';
import { createBoard } from './board';
import { OFFERS, PAGES } from './content';
import { el, reducedMotion } from './dom';
import { inkHeadline } from './headline';
import type { Theme } from './shell';

interface State {
  board: boolean;
  timer: boolean;
  theme: Theme;
}

interface Recipe {
  match: RegExp;
  tools: [tool: string, target: string][];
  change?: Partial<State>;
  summary?: string;
  reply: string | (() => string);
}

// Checked in this order, so the narrower requests come first.
const RECIPES: Recipe[] = [
  {
    match: /winamp|nineties|\b90s\b|retro|\bskin\b/i,
    tools: [
      ['ui_read_file', 'core/theme.css'],
      ['ui_write_file', 'skin/winamp.css'],
      ['ui_patch_file', 'FEATURES.md'],
    ],
    change: { theme: 'winamp' },
    summary: 'Winamp skin from the nineties',
    reply: 'Done. It really whips the llama. Actual app theme may vary based on the model being used.',
  },
  {
    match: /\bdark\b/i,
    tools: [['ui_patch_file', 'core/theme.css']],
    change: { theme: 'dark' },
    summary: 'Switch to the dark theme',
    reply: 'Dark it is.',
  },
  {
    match: /\blight\b/i,
    tools: [['ui_patch_file', 'core/theme.css']],
    change: { theme: 'light' },
    summary: 'Switch to the light theme',
    reply: 'Back to a light page.',
  },
  {
    match: /sepia|serif|theme|warm|reading|paper/i,
    tools: [
      ['ui_read_file', 'core/theme.css'],
      ['ui_patch_file', 'core/theme.css'],
    ],
    change: { theme: 'reading' },
    summary: 'Warm sepia theme with a serif face',
    reply: 'Done. Warm paper, brown ink and a serif face for your notes.',
  },
  {
    match: /pomodoro|timer|clock/i,
    tools: [
      ['ui_read_file', 'FEATURES.md'],
      ['ui_write_file', 'timer/timer.js'],
      ['ui_patch_file', 'FEATURES.md'],
    ],
    change: { timer: true },
    summary: 'Add a Pomodoro timer to the header',
    reply: 'There is a 25 minute timer at the top right. Press Start when you are ready.',
  },
  {
    match: /garage|did i|wrote|write|summar/i,
    tools: [
      ['data_search_notes', 'garage'],
      ['data_read_note', 'Garage weekend'],
    ],
    reply: () => {
      // Read from the board, so the answer stays true after cards have been moved.
      const list = (label: string, tasks: string[]) => (tasks.length ? ` ${label}: ${tasks.join(', ')}.` : '');
      const open = list('In progress', board.texts('doing')) + list('Still to do', board.texts('todo'));
      return `In “Garage weekend” you wrote that the shelving goes on the left wall, which is 2.4 m across and not 3.${open || ' Nothing is waiting to be done.'}`;
    },
  },
  {
    match: /kanban|board|column|task/i,
    tools: [
      ['ui_read_file', 'FEATURES.md'],
      ['ui_write_file', 'board/board.js'],
      ['ui_write_file', 'board/board.css'],
    ],
    change: { board: true },
    summary: 'Add a Kanban board for tasks',
    reply: 'Your tasks are now in three columns. Drag them where they belong, or press Ctrl+Shift+Z to go back.',
  },
];
// ------------------------------------------------------------------ helpers

// The markup is already in the page (shell.ts, written in by the build).
const app = document.querySelector<HTMLDivElement>('#app')!;

const $ = <T extends Element = HTMLElement>(selector: string) => app.querySelector<T>(selector)!;
const $$ = <T extends Element = HTMLElement>(selector: string) => [...app.querySelectorAll<T>(selector)];

/** A duration in milliseconds, or none at all for people who asked for less motion. */
const ms = (duration: number) => (reducedMotion ? 0 : duration);
const wait = (duration: number) => new Promise<void>((done) => setTimeout(done, ms(duration)));
const wide = matchMedia('(min-width: 1200px)');

/** Reveal `text` a few characters at a time through `write`. */
function type(text: string, perChar: number, write: (shown: string) => void) {
  if (reducedMotion) {
    write(text);
    return Promise.resolve();
  }
  const cursor = { at: 0 };
  return new Promise<void>((done) => {
    animate(cursor, {
      at: text.length,
      duration: text.length * perChar,
      ease: 'linear',
      onUpdate: () => write(text.slice(0, Math.round(cursor.at))),
      onComplete: () => {
        write(text);
        done();
      },
    });
  });
}

// ------------------------------------------------------------------ the page's "interface"

const savedTheme = (localStorage.getItem('theme') as Theme | null) ?? 'system';
let state: State = { board: false, timer: false, theme: savedTheme };

function applyTheme(theme: Theme) {
  const change = () => {
    if (theme === 'system') delete document.documentElement.dataset.appearance;
    else document.documentElement.dataset.appearance = theme;
    for (const button of $$('[data-theme-choice]')) {
      const current = button.dataset.themeChoice === theme;
      button.setAttribute('aria-pressed', String(current));
      const key = button.querySelector('.key');
      if (key) key.textContent = current ? 'current' : '';
    }
    moveMarker(false); // a theme may change how tall the rows are
  };
  if (!reducedMotion && document.startViewTransition) document.startViewTransition(change);
  else change();
}

/** A theme the visitor picked themselves: remembered, and not a change for Undo. */
function chooseTheme(theme: Theme) {
  state = { ...state, theme };
  localStorage.setItem('theme', theme);
  applyTheme(theme);
}

const board = createBoard($('.sheet'), $('.editor'));

const timer = { left: 25 * 60, tick: 0 };

function showClock() {
  const minutes = String(Math.floor(timer.left / 60)).padStart(2, '0');
  $('.timer .time').textContent = `${minutes}:${String(timer.left % 60).padStart(2, '0')}`;
  $('[data-act="timer"]').textContent = timer.tick ? 'Pause' : 'Start';
}

function stopClock() {
  clearInterval(timer.tick);
  timer.tick = 0;
}

function toggleClock() {
  if (timer.tick) stopClock();
  else {
    timer.tick = window.setInterval(() => {
      timer.left -= 1;
      if (timer.left <= 0) {
        stopClock();
        timer.left = 25 * 60;
      }
      showClock();
    }, 1000);
  }
  showClock();
}

function showTimer(on: boolean) {
  const box = $('.timer');
  stopClock();
  timer.left = 25 * 60;
  showClock();
  box.hidden = !on;
  if (on) animate(box, { opacity: [0, 1], y: [-14, 0], duration: ms(500), ease: 'out(4)' });
}

function setState(next: State) {
  const previous = state;
  state = next;
  if (next.theme !== previous.theme) applyTheme(next.theme);
  if (next.board !== previous.board) board.show(next.board);
  if (next.timer !== previous.timer) showTimer(next.timer);
}

// ------------------------------------------------------------------ versions and undo

interface Version {
  id: string;
  summary: string;
  before: State;
  after: State;
}

const versions: Version[] = []; // newest first
const shortId = () => Math.floor(Math.random() * 0x10000000).toString(16).padStart(7, '0');

function commit(summary: string, change: Partial<State>) {
  const before = state;
  const after = { ...state, ...change };
  versions.unshift({ id: shortId(), summary, before, after });
  setState(after);
  renderVersions(true);
}

/** Put back only what the last change altered, so a theme picked since then stays. */
function undo() {
  if (busy) return;
  const last = versions.shift();
  if (!last) return;
  const next = { ...state };
  if (last.before.board !== last.after.board) next.board = last.before.board;
  if (last.before.timer !== last.after.timer) next.timer = last.before.timer;
  if (last.before.theme !== last.after.theme) next.theme = last.before.theme;
  setState(next);
  renderVersions(false);
}

function renderVersions(added: boolean) {
  const entry = (id: string, summary: string, current: boolean) => {
    const item = el('li');
    item.append(el('span', 'id', id), el('span', 'summary', summary));
    if (current) item.append(el('span', 'badge', 'current'));
    else {
      const restore = el('button', 'link', 'Restore');
      restore.dataset.restore = id;
      item.append(restore);
    }
    return item;
  };
  $('.history').replaceChildren(
    ...versions.map((v, i) => entry(v.id, v.summary, i === 0)),
    entry('default', 'The interface you started with', versions.length === 0),
  );

  const change = $('.sb-change');
  change.hidden = versions.length === 0;
  if (versions.length) $('.sb-change .sb-clip').textContent = versions[0].summary;
  if (added) {
    animate([$('.history li'), change], { opacity: [0, 1], x: [-10, 0], duration: ms(450), ease: 'out(3)' });
  }
}

function restore(id: string) {
  if (busy) return;
  if (id === 'default') {
    const theme = (localStorage.getItem('theme') as Theme | null) ?? 'system';
    commit('Restore the original interface', { board: false, timer: false, theme });
    return;
  }
  const version = versions.find((v) => v.id === id);
  if (version) commit(`Restore: ${version.summary.replace(/^Restore: /, '')}`, version.after);
}

// ------------------------------------------------------------------ the AI panel

const dock = $('.dock');
const log = $('.log');
const input = $<HTMLTextAreaElement>('.composer textarea');
let panelOpen = false;
let busy = false;

function setPanel(open: boolean, animated = true) {
  panelOpen = open;
  app.classList.toggle('panel-open', open);
  dock.inert = !open;
  const width = open ? Math.min(310, innerWidth) : 0;
  if (animated) animate(dock, { width, duration: ms(260), ease: 'out(3)', onComplete: () => moveMarker() });
  else utils.set(dock, { width });
}

function newSession() {
  if (busy) return;
  const hint = el('div', 'hint');
  hint.append(
    el('p', '', 'Pick a request under the sample note, or type your own. Watch the page, then undo it from the status bar.'),
  );
  log.replaceChildren(hint);
}

function addToLog<T extends HTMLElement>(node: T): T {
  log.querySelector('.hint')?.remove();
  log.append(node);
  animate(node, { opacity: [0, 1], y: [6, 0], duration: ms(260), ease: 'out(3)' });
  log.scrollTop = log.scrollHeight;
  return node;
}

function setAiState(working: boolean) {
  busy = working;
  for (const label of $$('[data-ai-status]')) label.textContent = `Demo AI · ${working ? 'working…' : 'ready'}`;
  for (const dot of $$('[data-dot]')) dot.classList.toggle('busy', working);
  $('.stage-state').textContent = working ? 'Demo AI is working…' : 'Saved';
  $<HTMLButtonElement>('.composer .send').disabled = working;
  for (const button of $$<HTMLButtonElement>('[data-ask]')) button.disabled = working;
}

/** Light up the sentences an answer came from. */
function showSource() {
  const marks = $$('.sheet mark');
  animate(marks, {
    backgroundSize: ['0% 100%', '100% 100%'],
    delay: stagger(ms(350)),
    duration: ms(600),
    ease: 'inOut(2)',
  });
  setTimeout(() => animate(marks, { backgroundSize: '0% 100%', duration: ms(500), ease: 'in(2)' }), 6000);
}

/** How much of the sample note is on screen, from 0 to 1. */
function stageVisible() {
  const box = $('.stage').getBoundingClientRect();
  const view = editor.getBoundingClientRect();
  return Math.max(0, Math.min(box.bottom, view.bottom) - Math.max(box.top, view.top)) / box.height;
}

/**
 * One request, from the text box to the changed page. `typed`: the visitor wrote it.
 * `unprompted`: the opening demonstration, which must not move the page under the reader.
 */
async function ask(text: string, { typed = false, unprompted = false } = {}) {
  if (busy) return;
  const recipe = RECIPES.find((r) => r.match.test(text));
  setAiState(true);
  // A narrow screen has no room for both, so the panel only opens there when the answer is in it.
  const answerOnly = !recipe?.change;
  if (wide.matches || answerOnly) setPanel(true);
  else if (panelOpen) setPanel(false);
  const usesStage = recipe && (recipe.change?.board !== undefined || answerOnly);
  if (usesStage && !unprompted && stageVisible() < 0.75) goTo('reshape', '.stage');

  if (!typed) await type(text, 22, (shown) => (input.value = shown));
  await wait(260);
  input.value = '';
  addToLog(el('div', 'msg user', text));

  if (!recipe) {
    addToLog(
      el('div', 'msg', 'This page only knows a few tricks: a board, a timer, a theme, or a question about the garage. In the app your request goes to the AI you connect.'),
    );
    setAiState(false);
    return;
  }

  const change = recipe.change;
  const already = change && (Object.keys(change) as (keyof State)[]).every((key) => state[key] === change[key]);
  if (already) {
    await wait(300);
    addToLog(el('div', 'msg', 'That is already in place. Undo it from the status bar and ask again.'));
    setAiState(false);
    return;
  }

  for (const [tool, target] of recipe.tools) {
    const line = addToLog(el('div', 'tool'));
    const status = el('span', 'tool-state', 'running');
    line.append(el('span', 'tool-name', `${tool} ${target}`), status);
    await wait(430);
    line.classList.add('completed');
    status.textContent = 'done';
  }

  if (change && recipe.summary) commit(recipe.summary, change);
  else showSource();

  const reply = addToLog(el('div', 'msg'));
  const answer = typeof recipe.reply === 'function' ? recipe.reply() : recipe.reply;
  await type(answer, 11, (shown) => {
    reply.textContent = shown;
    log.scrollTop = log.scrollHeight;
  });
  setAiState(false);
}

// ------------------------------------------------------------------ navigation

const editor = $('.editor');
const rows = $$<HTMLAnchorElement>('.row');
let activePage = '';

function goTo(id: string, selector = '') {
  const target = selector ? $(selector) : $(`#${id}`);
  const offset = target.getBoundingClientRect().top - editor.getBoundingClientRect().top;
  const top = id === 'reshape' && !selector ? 0 : editor.scrollTop + offset - (selector ? 24 : 0);
  editor.scrollTo({ top, behavior: reducedMotion ? 'auto' : 'smooth' });
}

function moveMarker(animated = true) {
  const current = rows.find((r) => r.dataset.go === activePage);
  const marker = $('.marker');
  marker.hidden = !current || current.hidden;
  if (!current) return;
  animate(marker, {
    y: current.offsetTop,
    height: current.offsetHeight,
    duration: animated ? ms(380) : 0,
    ease: 'out(4)',
  });
}

/** The page being read is the last one whose top has passed the upper part of the view. */
function followScroll() {
  const line = editor.getBoundingClientRect().top + editor.clientHeight * 0.35;
  const atEnd = editor.scrollTop + editor.clientHeight >= editor.scrollHeight - 4;
  const passed = $$('.page').filter((page) => page.getBoundingClientRect().top <= line);
  const page = atEnd ? $$('.page').at(-1)! : (passed.at(-1) ?? $('.page'));
  if (page.id === activePage) return;
  activePage = page.id;
  for (const r of rows) r.toggleAttribute('aria-current', r.dataset.go === activePage);
  $('.sb-words').textContent = `${(page.textContent ?? '').trim().split(/\s+/).length} words`;
  moveMarker();
}

function search(query: string) {
  const q = query.trim().toLowerCase();
  let shown = 0;
  for (const r of rows) {
    const text = `${r.textContent} ${$(`#${r.dataset.go}`).textContent}`.toLowerCase();
    r.hidden = !text.includes(q);
    if (!r.hidden) shown += 1;
  }
  $('.list-empty').hidden = shown > 0;
  moveMarker(false);
}

function closeMenus(except?: Element) {
  for (const m of $$('.menu')) {
    if (m === except) continue;
    m.querySelector<HTMLElement>('.drop')!.hidden = true;
    m.querySelector('.top')!.setAttribute('aria-expanded', 'false');
  }
}

function toggleMenu(button: Element) {
  const holder = button.parentElement!;
  const drop = holder.querySelector<HTMLElement>('.drop')!;
  const open = drop.hidden;
  closeMenus(holder);
  drop.hidden = !open;
  button.setAttribute('aria-expanded', String(open));
  if (open) animate(drop, { opacity: [0, 1], y: [-4, 0], duration: ms(120), ease: 'out(2)' });
}

async function copyCommands(button: HTMLElement) {
  try {
    await navigator.clipboard.writeText($('.code code').textContent ?? '');
    button.textContent = 'Copied';
  } catch {
    button.textContent = 'Select the text to copy';
  }
  setTimeout(() => (button.textContent = 'Copy'), 2000);
}

// ------------------------------------------------------------------ events

let visitorHasActed = false;
for (const event of ['pointerdown', 'keydown', 'wheel', 'touchstart']) {
  addEventListener(event, () => (visitorHasActed = true), { once: true, passive: true });
}

app.addEventListener('click', (event) => {
  const target = event.target as Element;
  const top = target.closest('.menu > .top');
  if (top) return toggleMenu(top);

  const control = target.closest<HTMLElement>('[data-go], [data-ask], [data-act], [data-theme-choice], [data-restore]');
  closeMenus();
  if (!control) return;
  const { go, ask: request, act, themeChoice, restore: version } = control.dataset;

  if (go) {
    event.preventDefault();
    history.replaceState(null, '', `#${go}`);
    goTo(go);
  }
  if (request) void ask(request);
  if (themeChoice) chooseTheme(themeChoice as Theme);
  if (version) restore(version);
  if (act === 'panel-toggle') setPanel(!panelOpen);
  if (act === 'panel-close') setPanel(false);
  if (act === 'panel-focus') {
    setPanel(true);
    input.focus({ preventScroll: true });
  }
  if (act === 'new-session') newSession();
  if (act === 'undo') undo();
  if (act === 'timer') toggleClock();
  if (act === 'copy') void copyCommands(control);
});

$('.composer').addEventListener('submit', (event) => {
  event.preventDefault();
  const text = input.value.trim();
  if (text) void ask(text, { typed: true });
});

input.addEventListener('keydown', (event) => {
  if (event.key === 'Enter' && !event.shiftKey) {
    event.preventDefault();
    $<HTMLFormElement>('.composer').requestSubmit();
  }
});

// The app's own shortcuts work here too.
addEventListener('keydown', (event) => {
  const command = event.ctrlKey || event.metaKey;
  const typing = (event.target as Element).matches('input, textarea');
  if (command && event.key.toLowerCase() === 'k') {
    event.preventDefault();
    setPanel(!panelOpen);
    if (panelOpen) input.focus({ preventScroll: true });
  } else if (command && event.shiftKey && event.key.toLowerCase() === 'z' && !typing) {
    event.preventDefault();
    undo();
  } else if (event.key === 'Escape') {
    closeMenus();
    if (panelOpen && dock.contains(document.activeElement)) setPanel(false);
  }
});

$<HTMLInputElement>('.search input').addEventListener('input', (event) => {
  search((event.target as HTMLInputElement).value);
});
editor.addEventListener('scroll', followScroll, { passive: true });
wide.addEventListener('change', () => setPanel(wide.matches, false));
addEventListener('resize', () => moveMarker(false));

// ------------------------------------------------------------------ entrance

function intro() {
  if (reducedMotion) return;
  animate(svg.createDrawable('.titlebar .logo path'), {
    draw: ['0 0', '0 1'],
    delay: stagger(110),
    duration: 700,
    ease: 'inOut(2)',
  });
  void inkHeadline($('.hero h1'));
  animate('[data-intro]', {
    opacity: [0, 1],
    y: [14, 0],
    delay: stagger(90, { start: 350 }),
    duration: 700,
    ease: 'out(3)',
  });
  animate('.row', { opacity: [0, 1], x: [-10, 0], delay: stagger(45, { start: 200 }), duration: 500, ease: 'out(3)' });
}

/** Each page below the first draws its rule and brings its parts in as it comes into view. */
function revealOnScroll() {
  if (reducedMotion) return;
  utils.set('[data-reveal]', { opacity: 0 });
  utils.set('.rule', { scaleX: 0 });
  const observer = new IntersectionObserver(
    (entries) => {
      const seen = entries.filter((e) => e.isIntersecting).map((e) => e.target as HTMLElement);
      seen.forEach((node) => observer.unobserve(node));
      const rules = seen.filter((node) => node.matches('.rule'));
      const parts = seen.filter((node) => !node.matches('.rule'));
      if (rules.length) animate(rules, { scaleX: 1, duration: 900, ease: 'inOut(3)' });
      if (parts.length) {
        animate(parts, { opacity: 1, y: [16, 0], delay: stagger(70), duration: 650, ease: 'out(3)' });
      }
    },
    { rootMargin: '0px 0px -8% 0px' },
  );
  $$('[data-reveal], .rule').forEach((node) => observer.observe(node));

  const mark = svg.createDrawable('.colophon .logo path');
  utils.set(mark, { draw: '0 0' });
  new IntersectionObserver((entries, self) => {
    if (!entries[0].isIntersecting) return;
    self.disconnect();
    animate(mark, { draw: '0 1', delay: stagger(140), duration: 900, ease: 'inOut(2)' });
  }).observe($('.colophon'));
}

// ------------------------------------------------------------------ start

applyTheme(state.theme);
newSession();
renderVersions(false);
setPanel(wide.matches, false);
revealOnScroll();
intro();
// The animations now hold what index.html had hidden until this script arrived.
document.documentElement.classList.remove('intro');
followScroll();
moveMarker(false);
if (location.hash && PAGES.some((p) => `#${p.id}` === location.hash)) goTo(location.hash.slice(1));
else editor.focus({ preventScroll: true }); // so the arrow keys and Space scroll straight away

// Show the idea once without being asked, unless the visitor is already doing something.
setTimeout(() => {
  if (visitorHasActed || reducedMotion || location.hash || document.hidden || stageVisible() < 0.5) return;
  void ask(OFFERS[0], { unprompted: true });
}, 2200);
