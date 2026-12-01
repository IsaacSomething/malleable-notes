// Welcome / "connect your AI" window. Everything here is plain DOM code that
// talks to the Rust core through a handful of commands. Text that comes from
// outside (model names, error messages) is only ever inserted as text.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

// Every privileged operation goes through one command that the core only honours
// while this page is showing (see onboarding.rs).
const call = (op, args) => invoke('setup_call', { op, args: args ?? {} });

const view = document.getElementById('view');
const STEPS = ['welcome', 'name', 'appearance', 'ai', 'try'];
const EXAMPLES = [
  'Summarise the notes I wrote this week',
  'Add a Kanban board for my tasks',
  'Put a Pomodoro timer in the header',
  'Switch to a warm sepia theme with a serif font',
];

const state = {
  step: 'welcome',
  appearance: 'system', // the saved base look: system | light | dark | reading
  version: '', // the app's version, for the About screen
  appName: 'Malleable Notes', // what the app is called now
  defaultName: 'Malleable Notes', // what it is called without a name of the user's own
  customName: '', // the user's own name, saved ('' while there is none)
  nameDraft: '', // what the name field holds
  maxNameChars: 40,
};

// ---------------------------------------------------------------- helpers

// Small DOM helpers, and the "connect an AI" screens, are shared with the AI panel's
// settings view (ai-connect.js).
const { h, btn, linkBtn, toast, setStatus } = window.AiConnect;

// Step 4, connecting an AI. A saved AI moves on to the last step.
const connectAi = window.AiConnect.create({
  call,
  rerender: () => render(),
  heading: () => [
    h('h1', {}, 'Connect your AI'),
    h(
      'p',
      { class: 'lead' },
      'Pick any AI you already use, including models running on your own computer. You can change this later from the AI menu.',
    ),
  ],
  footer: (connected) => [
    linkBtn('Skip for now', () => finish(false)),
    h('span', { class: 'spacer' }),
    connected ? btn('Continue', () => setStep('try'), 'primary') : '',
  ],
  onConnected: () => setStep('try'),
});
const active = () => connectAi.active();

function setStep(step) {
  state.step = step;
  connectAi.reset();
  render();
}

// The step to show for a name sent by the core: the numbered ones, or the
// separate "Start over", "Reset to the default interface", "About", "All changes", HTTP and
// "App size and usage" screens.
const stepFrom = (name) => (['ai', 'reset', 'resetui', 'about', 'history', 'http', 'usage'].includes(name) ? name : 'welcome');

// Set by a screen that keeps working while it is showing (the usage screen measures every couple of
// seconds): called when another screen takes its place, so it stops.
let stopView = null;

function render() {
  stopView?.();
  stopView = null;
  const n = STEPS.indexOf(state.step) + 1; // 0 for the "Start over", "About", "All changes", HTTP and usage screens
  document.getElementById('step-label').textContent = n ? `Step ${n} of ${STEPS.length}` : '';
  const progress = document.getElementById('progress');
  progress.style.width = `${(n / STEPS.length) * 100}%`;
  progress.parentElement.hidden = !n; // the track under the title bar is only for the numbered steps
  onSystemChange = null;
  onLookChange = null;
  const page = { welcome: welcomeView, name: nameView, appearance: appearanceView, ai: aiView, try: tryView, reset: resetView, resetui: resetUiView, about: aboutView, history: historyView, http: httpView, usage: usageView }[state.step]();
  view.replaceChildren(page);
  document.querySelector('.shell').scrollTop = 0; // the page scrolls as a whole (see onboarding.css)
}

function finish(openBar, prefill) {
  return call('finish', { open_bar: openBar, prefill: prefill || null }).catch((e) => toast(String(e)));
}

// ---------------------------------------------------------------- the app's name

/** Take the name the core reports (from `context`, or from saving one) and show it. */
function applyName(info) {
  state.defaultName = info.default_app_name || state.defaultName;
  state.maxNameChars = info.max_app_name_chars || state.maxNameChars;
  state.appName = info.app_name || state.defaultName;
  state.customName = info.custom_app_name || '';
  state.nameDraft = state.customName;
  document.getElementById('brand').textContent = state.appName;
  document.title = `Welcome to ${state.appName}`;
  // The in-window title bar (Windows) shows the name too. This only tells it to ask the
  // core again; it never carries the name itself.
  window.dispatchEvent(new Event('malleable:app-name'));
}

// ---------------------------------------------------------------- the base look

// The core puts the same attribute on every page of the app's UI. With none, the
// page follows the system.
function applyAppearance(name) {
  if (name === 'system') delete document.documentElement.dataset.appearance;
  else document.documentElement.dataset.appearance = name;
}

const systemDark = window.matchMedia('(prefers-color-scheme: dark)');
let onSystemChange = null; // set by the appearance step while it is showing
systemDark.addEventListener('change', () => onSystemChange?.());

// The theme can also be switched from the UI menu (Theme) while this page is showing; the core
// then changes the attribute on <html>. Keep what we know in step with it.
let onLookChange = null; // set by the appearance step while it is showing
new MutationObserver(() => {
  state.appearance = document.documentElement.dataset.appearance || 'system';
  onLookChange?.();
}).observe(document.documentElement, { attributes: true, attributeFilter: ['data-appearance'] });

/** The look actually showing: what was chosen, or what the system gives. */
const effectiveAppearance = () => (state.appearance === 'system' ? (systemDark.matches ? 'dark' : 'light') : state.appearance);

// ---------------------------------------------------------------- 1. welcome

function fact(title, text) {
  return h('div', {}, h('h3', {}, title), h('p', {}, text));
}

function welcomeView() {
  return h(
    'div',
    { class: 'page' },
    h('h1', {}, 'Notes that become whatever you need'),
    h(
      'p',
      { class: 'lead' },
      `${state.appName} is a note app whose look and features are rewritten, while you watch, by an AI that you connect. Want a Kanban board, a timer or a calmer design? Just ask for it.`,
    ),
    h(
      'div',
      { class: 'facts' },
      fact('Your notes stay on your computer', 'They live in a database on this machine. There is no account, and nothing leaves the computer unless you ask an online AI about your notes (you are asked first).'),
      fact('Describe changes, don’t code them', 'Press Ctrl+K and say what you want. Your AI edits the app’s interface in plain files and the app reloads in a blink.'),
      fact('Every change can be undone', 'Each change is saved as a version. Ctrl+Shift+Z undoes the last one, and your notes are never touched.'),
    ),
    h('h2', {}, 'Things people ask for'),
    h('div', { class: 'chips' }, EXAMPLES.map((t) => h('span', { class: 'chip' }, t))),
    h(
      'div',
      { class: 'actions' },
      linkBtn('Skip for now', () => finish(false)),
      h('span', { class: 'spacer' }),
      btn('Continue', () => setStep('name'), 'primary'),
    ),
  );
}

// ---------------------------------------------------------------- 2. the app's name

function nameView() {
  const status = h('div');
  let busy = false;
  const input = h('input', {
    type: 'text',
    id: 'app-name',
    value: state.nameDraft,
    maxlength: String(state.maxNameChars),
    placeholder: state.defaultName,
    autocomplete: 'off',
    spellcheck: 'false',
    'aria-describedby': 'app-name-hint',
    oninput: () => (state.nameDraft = input.value),
    onkeydown: (e) => {
      if (e.key === 'Enter') {
        e.preventDefault();
        go('appearance');
      }
    },
  });
  input.classList.add('big');

  // Save what was typed, then move on. Empty (or the default name) means "no name of my own".
  // Back saves too, so typing is never lost; a refusal from the core keeps you here.
  async function go(step) {
    if (busy) return;
    busy = true;
    try {
      const saved = await call('set_app_name', { name: input.value });
      applyName(saved);
    } catch (e) {
      setStatus(status, 'bad', String(e));
      busy = false;
      return;
    }
    setStep(step);
  }

  queueMicrotask(() => input.focus()); // the page is attached by the time this runs

  return h(
    'div',
    { class: 'page' },
    h('h1', {}, 'Name your app'),
    h('p', { class: 'lead' }, `${state.defaultName} is where it starts, but this app is yours to shape. Give it a name of your own.`),
    h(
      'div',
      { class: 'field' },
      h('label', { for: 'app-name' }, 'Name'),
      input,
      h(
        'div',
        { class: 'hint', id: 'app-name-hint' },
        `It appears in the window title, and your AI uses it when you talk about the app. Leave it empty to keep “${state.defaultName}”. You can change it later from Help, Welcome Tour.`,
      ),
    ),
    status,
    h(
      'div',
      { class: 'actions' },
      linkBtn('Back', () => go('welcome')),
      h('span', { class: 'spacer' }),
      btn('Continue', () => go('appearance'), 'primary'),
    ),
  );
}

// ---------------------------------------------------------------- 3. appearance

const LOOKS = [
  { id: 'light', name: 'Light', desc: 'White and clean.' },
  { id: 'dark', name: 'Dark', desc: 'A soft grey, easy at night.' },
  { id: 'reading', name: 'Reading', desc: 'Warm paper and a serif face for long notes.' },
];

/** A tiny drawing of the app in that look: a sidebar and a few lines of text. */
const swatch = (id) =>
  h(
    'span',
    { class: `swatch s-${id}`, 'aria-hidden': 'true' },
    h('span', { class: 'side' }, h('i'), h('i'), h('i', { class: 'short' })),
    h('span', { class: 'main' }, h('b'), h('i'), h('i'), h('i', { class: 'short' })),
  );

async function chooseAppearance(name) {
  state.appearance = name;
  applyAppearance(name); // this page is the preview
  try {
    await call('set_appearance', { appearance: name });
  } catch (e) {
    toast(String(e));
  }
}

function appearanceView() {
  const radios = [];
  const choices = h(
    'div',
    { class: 'choices', role: 'radiogroup', 'aria-label': 'Appearance' },
    LOOKS.map((look) => {
      const input = h('input', { type: 'radio', name: 'appearance', value: look.id, checked: effectiveAppearance() === look.id, onchange: () => choose(look.id) });
      radios.push(input);
      return h('label', { class: 'choice' }, input, swatch(look.id), h('span', { class: 'name' }, look.name), h('span', { class: 'desc' }, look.desc));
    }),
  );
  const followSystem = linkBtn('Follow my system setting instead', () => choose('system'));
  const syncChecked = () => radios.forEach((r) => (r.checked = r.value === effectiveAppearance()));
  const choose = async (name) => {
    await chooseAppearance(name);
    followSystem.hidden = name === 'system';
    syncChecked();
  };
  followSystem.hidden = state.appearance === 'system';
  // After "follow the system", the window's theme settles a moment later.
  onSystemChange = () => state.appearance === 'system' && syncChecked();
  // The look was switched from the UI menu.
  onLookChange = () => {
    followSystem.hidden = state.appearance === 'system';
    syncChecked();
  };

  return h(
    'div',
    { class: 'page' },
    h('h1', {}, 'Choose how it looks'),
    h('p', { class: 'lead' }, 'This is the base look of the whole app. It applies as soon as you pick it.'),
    choices,
    h('div', { class: 'after-choices' }, h('div', { class: 'note' }, 'Just a starting point: your AI can restyle anything on top of it.'), h('div', {}, followSystem)),
    h(
      'div',
      { class: 'actions' },
      linkBtn('Back', () => setStep('name')),
      h('span', { class: 'spacer' }),
      btn('Continue', () => setStep('ai'), 'primary'),
    ),
  );
}

// ---------------------------------------------------------------- 4. connect an AI

// The screens themselves live in ai-connect.js; `connectAi` is set up near the top.
const aiView = () => connectAi.view();

// ---------------------------------------------------------------- 5. try it

function tryView() {
  const a = active();
  const page = h('div', { class: 'page' });
  const aName = a ? (a.model ? `${a.label} · ${a.model}` : a.label) : '';
  page.append(
    a
      ? h('div', { class: 'connected' }, h('div', {}, h('div', { class: 'title' }, `Connected to ${aName}`), h('div', { class: 'muted' }, 'You’re ready to ask about your notes or reshape your app.')))
      : h('div', { class: 'connected none' }, h('div', {}, h('div', { class: 'title' }, 'No AI connected yet'), h('div', { class: 'muted' }, 'The notes app works fine without one, but you need an AI to change it.'), linkBtn('Connect one now', () => setStep('ai')))),
    h('h1', { style: 'margin-top:36px' }, 'How to change your app'),
    h(
      'ol',
      { class: 'how' },
      h('li', {}, 'Press ', h('kbd', {}, 'Ctrl'), ' ', h('kbd', {}, 'K'), ' anywhere in the app (or use the AI menu).'),
      h('li', {}, 'Ask about your notes, or describe what you want to change, in plain words.'),
      h('li', {}, 'For a change, watch the app rebuild itself. Undo with ', h('kbd', {}, 'Ctrl'), ' ', h('kbd', {}, 'Shift'), ' ', h('kbd', {}, 'Z'), ' or choose Restore Version in the UI menu.'),
    ),
  );
  if (a) {
    page.append(
      h('h2', {}, 'Try one of these'),
      h('div', { class: 'chips' }, EXAMPLES.map((t) => h('button', { class: 'chip', type: 'button', onclick: () => finish(true, t) }, t))),
    );
  }
  page.append(
    h('div', { class: 'note' }, 'Later: the AI menu has Set Up AI to switch or add an AI, and the UI menu has Tidy Up UI, which asks your AI to keep the app’s files organised once you have made many changes.'),
    h(
      'div',
      { class: 'actions' },
      btn('Done', () => finish(false)),
      a ? btn('Open the command bar', () => finish(true), 'primary') : '',
    ),
  );
  return page;
}

// ---------------------------------------------------------------- start over

function resetView() {
  const status = h('div');
  const count = h('span', {}, 'everything else stored in the database');
  const option = (checked, title, text) => {
    const box = h('input', { type: 'checkbox', checked });
    return { box, row: h('div', {}, h('label', { class: 'check' }, box, h('span', {}, h('strong', {}, title), h('br'), h('span', { class: 'muted' }, text)))) };
  };
  const notes = option(true, 'Erase my notes', ['Permanently deletes every note, and ', count, '. There is no undo. The automatic backups of your notes are deleted too; exports you made yourself stay in the data folder.']);
  const ui = option(true, 'Restore the default interface', 'Replaces the interface your AI built with the original design. The current one stays under UI, Restore Version.');
  const ai = option(false, 'Disconnect my AI', 'Removes the saved AI connections and API keys from this computer.');

  const go = btn('', async () => {
    go.disabled = true;
    setStatus(status, 'busy', 'Starting over…');
    try {
      await call('start_over', { erase_notes: notes.box.checked, reset_ui: ui.box.checked, forget_ai: ai.box.checked });
      // The core sends us to the welcome screen.
    } catch (e) {
      setStatus(status, 'bad', String(e));
      go.disabled = false;
    }
  }, 'erase');
  const label = () => (go.textContent = notes.box.checked ? 'Erase and start over' : 'Start over');
  notes.box.addEventListener('change', label);
  label();

  call('reset_info')
    .then((info) => {
      count.textContent = info.items === 1 ? 'the 1 item stored in the database' : `the ${info.items} items stored in the database`;
    })
    .catch(() => {});

  return h(
    'div',
    { class: 'page' },
    h('h1', {}, 'Start over'),
    h('p', { class: 'lead' }, 'Take the app back to how it was the first time you opened it. Choose what to clear:'),
    h('div', { class: 'facts' }, notes.row, ui.row, ai.row),
    h('div', { class: 'note' }, 'Either way, the welcome screens show again and the appearance goes back to following your system.'),
    status,
    h('div', { class: 'actions' }, linkBtn('Cancel', () => call('close').catch((e) => toast(String(e)))), h('span', { class: 'spacer' }), go),
  );
}

// ---------------------------------------------------------------- reset the interface

// "UI, Reset to Default UI…". Replacing the interface is not something to do by accident, so it
// takes three deliberate steps: type a word, click the button (which then asks to be clicked
// again), and click it again. The core checks the word as well (onboarding.rs, `reset_ui`).
const RESET_WORD = 'RESET';
const ARMED_FOR_MS = 5000; // the second click has to come within this long...
const SETTLE_MS = 700; // ...but not in the same moment: a double-click counts as one click

function resetUiView() {
  const status = h('div');
  let armedAt = 0; // when the first click came (0: the button has not been clicked)
  let armedTimer = null;
  let working = false;

  const typed = () => input.value.trim().toUpperCase() === RESET_WORD;

  // The button follows what has been done so far.
  function refresh() {
    go.disabled = working || !typed();
    go.textContent = working ? 'Resetting…' : armedAt ? 'Click again to reset the interface' : 'Reset the interface';
    go.classList.toggle('armed', !!armedAt && !working);
  }

  // Back to "not clicked yet": the time ran out, or the word was changed.
  function disarm() {
    clearTimeout(armedTimer);
    armedAt = 0;
    status.className = '';
    status.replaceChildren();
    refresh();
  }

  async function onGo() {
    if (working || !typed()) return;
    if (!armedAt) {
      armedAt = performance.now();
      armedTimer = setTimeout(disarm, ARMED_FOR_MS);
      setStatus(status, 'warn', 'Click the button again within 5 seconds to replace the interface. Nothing has changed yet.');
      refresh();
      return;
    }
    // Hardly later than the first click (a double-click, or a held key): not a second, deliberate one.
    if (performance.now() - armedAt < SETTLE_MS) return;
    working = true;
    clearTimeout(armedTimer);
    input.disabled = true;
    refresh();
    setStatus(status, 'busy', 'Resetting the interface…');
    try {
      await call('reset_ui', { confirm: input.value });
      await call('close'); // back to the notes, which now load the default interface
    } catch (e) {
      working = false;
      armedAt = 0;
      input.disabled = false;
      setStatus(status, 'bad', String(e));
      refresh();
    }
  }

  const input = h('input', {
    type: 'text',
    id: 'reset-word',
    placeholder: RESET_WORD,
    autocomplete: 'off',
    spellcheck: 'false',
    'aria-describedby': 'reset-word-hint',
    oninput: disarm,
    // Enter never resets anything: at most it moves on to the button.
    onkeydown: (e) => {
      if (e.key !== 'Enter') return;
      e.preventDefault();
      if (typed()) go.focus();
    },
  });
  const go = btn('Reset the interface', onGo, 'erase');
  refresh();
  queueMicrotask(() => input.focus()); // the page is attached by the time this runs

  return h(
    'div',
    { class: 'page' },
    h('h1', {}, 'Reset to the default interface'),
    h('p', { class: 'lead' }, 'This replaces the interface your AI built with the original design. Every feature, layout and style it added will be gone from view.'),
    h(
      'div',
      { class: 'facts' },
      fact('Your notes are not touched', 'Only the interface changes. The notes, and everything else stored in the app, stay as they are.'),
      fact('The interface you have now is kept as a version', 'It stays in the list under UI, Restore Version, so it can be brought back. View All Changes…, at the end of that list, shows every version.'),
    ),
    h(
      'div',
      { class: 'field' },
      h('label', { for: 'reset-word' }, `Type ${RESET_WORD} to confirm`),
      input,
      h('div', { class: 'hint', id: 'reset-word-hint' }, 'Then click the button, and click it once more to confirm.'),
    ),
    // Room is kept for the note that appears after the first click, so the button does not move
    // away from the pointer just before the second click.
    h('div', { class: 'reset-note' }, status),
    h('div', { class: 'actions' }, linkBtn('Cancel', () => call('close').catch((e) => toast(String(e)))), h('span', { class: 'spacer' }), go),
  );
}

// ---------------------------------------------------------------- about

function aboutView() {
  return h(
    'div',
    { class: 'page' },
    h('h1', {}, state.appName),
    h('p', { class: 'lead' }, 'A local-first note app whose look and features are rewritten, while you watch, by an AI that you connect.'),
    h(
      'div',
      { class: 'facts' },
      fact('Version', state.version || 'unknown'),
      // Renamed: still say what it is made from.
      state.customName ? fact('Made with', state.defaultName) : null,
      fact('Your notes stay on this computer', 'They live in a database on this machine, and File, Open Data Folder shows where. There is no account, and nothing leaves the computer unless you ask an online AI about your notes. You are asked first, and AI settings lets you allow every AI or none.'),
      fact('Every change can be undone', 'Each change to the interface is saved as a version. UI, Restore Version brings any of them back, and Ctrl+Shift+Z undoes the last one.'),
      fact('Built with', 'Rust and Tauri for the app, and Alpine.js in the default interface.'),
    ),
    h('div', { class: 'actions' }, h('span', { class: 'spacer' }), btn('Back to my notes', () => call('close').catch((e) => toast(String(e))), 'primary')),
  );
}

// ---------------------------------------------------------------- all changes

// The commit message of each version starts with a tag saying where it came from.
const VERSION_KINDS = { agent: 'AI change', manual: 'Edited by hand', restore: 'Restored', reset: 'Reset', auto: 'Automatic snapshot' };

function describeVersion(v) {
  const m = /^\[([a-z]+)\]\s*(.*)$/.exec(v.summary || '');
  return { kind: m ? VERSION_KINDS[m[1]] || '' : '', title: (m ? m[2] : v.summary) || 'Untitled change' };
}

// UI menu, Restore Version, View All Changes…: every version of the interface, newest first, each
// with a Restore link. Restoring saves the old version as a new one, so it deletes nothing.
function historyView() {
  const status = h('div');
  const list = h('div', {}, h('div', { class: 'skeleton' }), h('div', { class: 'skeleton' }), h('div', { class: 'skeleton' }));

  async function restore(v, button) {
    button.disabled = true;
    setStatus(status, 'busy', 'Restoring…');
    try {
      await call('restore_version', { id: v.id });
      setStatus(status, 'ok', `Restored version ${v.short_id}. It is the current version now, and your notes view uses it when you go back.`);
      await load();
    } catch (e) {
      setStatus(status, 'bad', String(e));
      button.disabled = false;
    }
  }

  function row(v, current) {
    const { kind, title } = describeVersion(v);
    const when = new Date(v.time);
    const detail = [Number.isNaN(when.getTime()) ? '' : when.toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' }), kind, v.short_id].filter(Boolean).join(' · ');
    const button = btn('Restore', () => restore(v, button), 'small');
    return h(
      'div',
      { class: 'panel' },
      h(
        'div',
        { class: 'row' },
        h('div', { class: 'grow' }, h('div', { class: 'title' }, title, current ? h('span', { class: 'badge ok' }, 'current') : null), h('div', { class: 'detail' }, detail)),
        current ? null : button,
      ),
    );
  }

  async function load() {
    try {
      const { versions, more } = await call('history');
      const rows = versions.length ? versions.map((v, i) => row(v, i === 0)) : [h('p', { class: 'muted' }, 'No versions yet.')];
      if (more) rows.push(h('div', { class: 'note' }, `Showing the newest ${versions.length} versions.`));
      list.replaceChildren(...rows);
    } catch (e) {
      list.replaceChildren();
      setStatus(status, 'bad', `Couldn’t load the changes: ${e}`);
    }
  }
  load();

  return h(
    'div',
    { class: 'page' },
    h('h1', {}, 'All changes'),
    h('p', { class: 'lead' }, 'Every version of the interface, newest first. Restoring one deletes nothing: it is saved as a new version, so you can undo that too. Your notes are never touched.'),
    status,
    list,
    h('div', { class: 'actions' }, h('span', { class: 'spacer' }), btn('Back to my notes', () => call('close').catch((e) => toast(String(e))), 'primary')),
  );
}

// ---------------------------------------------------------------- HTTP endpoint and token

// AI menu, HTTP Endpoint and Token…: what another AI tool on this computer needs to reach the app
// over HTTP. The token never comes to this page. Copy asks the core to put it on the clipboard, so
// it is handed out only by a click here: the notes page can open this screen, but opening it
// replaces the notes page, so it can't press Copy.
function httpView() {
  const status = h('div');
  const body = h('div', {}, h('div', { class: 'skeleton' }), h('div', { class: 'skeleton' }));
  const back = () => call('close').catch((e) => toast(String(e)));
  const actions = h('div', { class: 'actions' }, h('span', { class: 'spacer' }), btn('Back to my notes', back, 'primary'));

  async function copy(button) {
    button.disabled = true;
    try {
      await call('copy_http');
      setStatus(status, 'ok', 'Copied. Paste it into the other tool’s settings.');
    } catch (e) {
      setStatus(status, 'bad', `Couldn’t copy it: ${e}`);
    }
    button.disabled = false;
  }

  call('http_info').then(
    (info) => {
      if (!info.enabled) {
        body.replaceChildren(
          h('p', { class: 'lead' }, 'The HTTP connection is turned off.'),
          h(
            'div',
            { class: 'note' },
            'To turn it on, set ',
            h('code', {}, 'http_enabled = true'),
            ' under ',
            h('code', {}, '[mcp]'),
            ' in config.toml and restart the app. File, Open Data Folder shows where that file is. The AI menu’s other two items connect a tool without it.',
          ),
        );
        return;
      }
      const copyBtn = btn('Copy address and token', () => copy(copyBtn), 'primary');
      body.replaceChildren(
        h('p', { class: 'lead' }, 'Another AI tool on this computer, such as Claude Code or Cursor, can work on this app over HTTP. It needs this address and the token.'),
        h(
          'div',
          { class: 'facts' },
          fact('Address', h('code', {}, info.url)),
          fact('Token', ['Kept in ', h('code', {}, info.token_path), '. Copy puts it on the clipboard with the address and the command that adds this app to Claude Code.']),
        ),
        h('div', { class: 'note' }, 'Anyone with the token can read and change your notes and this interface, so give it only to tools you trust. To make a new one, delete that file and restart the app.'),
      );
      actions.replaceChildren(linkBtn('Back to my notes', back), h('span', { class: 'spacer' }), copyBtn);
    },
    (e) => {
      body.replaceChildren();
      setStatus(status, 'bad', `Couldn’t load the connection details: ${e}`);
    },
  );

  return h('div', { class: 'page' }, h('h1', {}, 'HTTP endpoint and token'), body, status, actions);
}

// ---------------------------------------------------------------- app size and usage

// Help, App Size and Usage…: how much memory and processor the app is using, by part, and how much
// space it takes on disk (the core works them out).
// Memory is measured again every 2 seconds while the page is visible. Processor time comes as a
// running total, so the share is worked out here from the last two samples.

const USAGE_UNITS = ['B', 'KB', 'MB', 'GB', 'TB'];

function formatBytes(n) {
  let i = 0;
  let v = n;
  while (v >= 1024 && i < USAGE_UNITS.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(i >= 2 && v < 100 ? 1 : 0)} ${USAGE_UNITS[i]}`;
}

function formatShare(value) {
  if (value == null) return '';
  return value > 0 && value < 1 ? '<1%' : `${Math.round(value)}%`;
}

function usageTable(rows, total) {
  const line = (cells, cls) => h('tr', cls ? { class: cls } : {}, ...cells.map((c, i) => h('td', i ? { class: 'num' } : {}, c)));
  return h('table', { class: 'usage' }, h('tbody', {}, ...rows.map((r) => line(r)), total ? line(total, 'total') : null));
}

function usageView() {
  const status = h('div');
  const body = h('div', {}, h('div', { class: 'skeleton' }), h('div', { class: 'skeleton' }), h('div', { class: 'skeleton' }));
  const back = () => call('close').catch((e) => toast(String(e)));
  const refreshButton = linkBtn('Refresh', () => sample(true));
  const actions = h('div', { class: 'actions' }, refreshButton, h('span', { class: 'spacer' }), btn('Back to my notes', back, 'primary'));

  let previous = null;
  let shares = {};
  let timer;
  let stopped = false;
  stopView = () => {
    stopped = true;
    clearTimeout(timer);
  };

  function draw(u) {
    const sections = [];
    if (u.memory) {
      const cpu = (id) => formatShare(shares[id]);
      const known = Object.values(shares);
      sections.push(
        h('h2', {}, 'Memory and processor, now'),
        usageTable(
          u.memory.groups.map((g) => [g.label, formatBytes(g.bytes), cpu(g.id)]),
          ['Total', formatBytes(u.memory.total_bytes), known.length ? formatShare(known.reduce((a, b) => a + b, 0)) : ''],
        ),
        h(
          'div',
          { class: 'note' },
          'Memory is what each program keeps to itself, which is what Task Manager shows. The web views are Microsoft’s WebView2, which this app starts to show the notes and the AI panel. The AI helper program is listed only while one is running. Processor is a share of the whole computer.',
        ),
      );
    } else {
      sections.push(h('div', { class: 'note' }, 'Memory use can only be read on Windows.'));
    }
    const notes = `${u.disk.notes} ${u.disk.notes === 1 ? 'note' : 'notes'}`;
    sections.push(
      h('h2', {}, 'On disk'),
      usageTable(
        u.disk.rows.map((r) => [r.temporary ? [r.label, h('span', { class: 'muted' }, ' (temporary)')] : r.label, formatBytes(r.bytes)]),
        ['Total', formatBytes(u.disk.total_bytes)],
      ),
      h(
        'div',
        { class: 'note' },
        `These are the sizes of the files themselves, so they read lower than Explorer’s “Size on disk”. ${notes}. Interface history only grows: every change to the interface is kept so it can be undone. The database log is space the database gives back by itself.`,
      ),
    );
    body.replaceChildren(...sections);
  }

  async function sample(refresh = false) {
    if (stopped) return;
    refreshButton.disabled = true;
    try {
      const next = await call('usage', { refresh });
      if (stopped) return;
      if (previous?.memory && next.memory && next.taken_at_ms - previous.taken_at_ms >= 500) {
        const available = (next.taken_at_ms - previous.taken_at_ms) * 10000 * Math.max(1, next.cores); // in 100 ns
        shares = {};
        for (const g of next.memory.groups) {
          const was = previous.memory.groups.find((p) => p.id === g.id);
          if (was) shares[g.id] = (Math.max(0, g.cpu_100ns - was.cpu_100ns) / available) * 100;
        }
      }
      previous = next;
      status.replaceChildren();
      draw(next);
    } catch (e) {
      if (!stopped) setStatus(status, 'bad', `Couldn’t measure it: ${e}`);
    }
    refreshButton.disabled = false;
  }

  // Measure now, then every 2 s while the page is visible.
  const loop = async () => {
    if (stopped) return;
    if (document.visibilityState === 'visible') await sample();
    timer = setTimeout(loop, 2000);
  };
  loop();

  return h(
    'div',
    { class: 'page' },
    h('h1', {}, 'App size and usage'),
    h('p', { class: 'lead' }, 'How much memory and processor this app is using, and how much space it takes on disk. It grows as you ask the AI to build more.'),
    status,
    body,
    actions,
  );
}

// ---------------------------------------------------------------- start

async function init() {
  try {
    const ctx = await call('context');
    state.step = stepFrom(ctx.step);
    state.version = ctx.version || '';
    // Opened again from the menu: paint in the look the user already chose.
    state.appearance = ctx.appearance || 'system';
    applyAppearance(state.appearance);
    applyName(ctx);
    await connectAi.load();
  } catch (e) {
    view.textContent = `Couldn’t start the setup window: ${e}`;
    return;
  } finally {
    document.documentElement.classList.add('ready'); // the page was hidden until now
  }
  render();
}

listen('setup:goto', async (e) => {
  await connectAi.load().catch(() => {}); // on failure the AIs we already know stay
  // The look and the name may have changed under us (Start over resets both).
  const ctx = await call('context').catch(() => null);
  if (ctx) {
    state.appearance = ctx.appearance || 'system';
    state.version = ctx.version || state.version;
    applyAppearance(state.appearance);
    applyName(ctx);
  }
  setStep(stepFrom(e.payload));
});

init();
