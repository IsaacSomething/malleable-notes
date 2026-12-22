// Welcome / "connect your AI" window. Everything here is plain DOM code that
// talks to the Rust core through a handful of commands. Text that comes from
// outside (model names, error messages) is only ever inserted as text.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

// Every privileged operation goes through one command. The core honours it only with the key it put
// in this page's address, which the notes page has no way to read (see onboarding.rs).
const key = new URLSearchParams(location.search).get('key');
const call = (op, args) => invoke('setup_call', { op, args: args ?? {}, key });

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
  appName: 'Malleable Notes', // what the app is called now
  defaultName: 'Malleable Notes', // what it is called without a name of the user's own
  customName: '', // the user's own name, saved ('' while there is none)
  nameDraft: '', // what the name field holds
  maxNameChars: 40,
  firstRun: false, // the welcome flow has not been finished
  problem: '', // what the problem screen says
  problemHeading: '', // its heading, when it is not about the settings
  historyNote: null, // the note the history screen was opened for (null: the list of notes)
  damaged: '', // what the backups screen says about a database found damaged
};

// ---------------------------------------------------------------- helpers

// Small DOM helpers, and the "connect an AI" screens, are shared with the AI panel's
// settings view (ai-connect.js).
const { h, btn, linkBtn, twiceBtn, toast, setStatus, ARMED_FOR_MS, SETTLE_MS } = window.AiConnect;

// The "connect an AI" screens, in two places that share one set of AIs and one look:
//  * step 4 of the welcome flow: Skip, Continue, and a saved AI moves on to the last step;
//  * the AI menu's Set Up AI (`aisettings`), a screen of its own for any time after the welcome
//    flow: no step count, no Skip, and a saved AI leaves you on the list, ending in Back to my notes.
const inSettings = () => state.step === 'aisettings';
const connectAi = window.AiConnect.create({
  call,
  rerender: () => render(),
  heading: () =>
    inSettings()
      ? [
          h('h1', {}, 'Set up AI'),
          h('p', { class: 'lead' }, 'Choose which AI your app uses, switch between the ones you have added, or add another. A change applies as soon as you make it.'),
        ]
      : [
          h('h1', {}, 'Connect your AI'),
          h(
            'p',
            { class: 'lead' },
            'Pick any AI you already use, including models running on your own computer. You can change this later from the AI menu.',
          ),
        ],
  footer: (connected) =>
    inSettings()
      ? [h('span', { class: 'spacer' }), backToNotes()]
      : [
          linkBtn('Back', () => setStep('appearance')),
          linkBtn('Skip for now', () => finish(false)),
          h('span', { class: 'spacer' }),
          connected ? btn('Continue', () => setStep('try'), 'primary') : '',
        ],
  onConnected: () => {
    if (!inSettings()) return setStep('try');
    connectAi.reset(); // out of the form, back to the list
    const now = connectAi.active();
    toast(now ? `${now.label} is your AI now` : 'Saved');
    render();
  },
});
const active = () => connectAi.active();

function setStep(step) {
  state.step = step;
  connectAi.reset();
  render();
}

// The step to show for a name sent by the core: the numbered ones, or the
// separate "Set up AI", "Start over", "Reset to the default interface", "All changes", HTTP,
// "App size and usage", "Ideas to build", "Local models", "Libraries", "Trash", "Note history",
// "Import notes", "Export notes", "Restore a backup" and settings problem screens. (The welcome
// flow's own "ai" step is never sent by the core: the page moves to it itself.)
const stepFrom = (name) => (['aisettings', 'reset', 'resetui', 'history', 'http', 'usage', 'ideas', 'localmodels', 'libraries', 'trash', 'notehistory', 'import', 'export', 'backups', 'problem'].includes(name) ? name : 'welcome');

// Set by a screen that keeps working while it is showing (the usage screen measures every couple of
// seconds): called when another screen takes its place, so it stops.
let stopView = null;

function render() {
  stopView?.();
  stopView = null;
  const n = STEPS.indexOf(state.step) + 1; // 0 for the screens that are not part of the welcome flow
  document.getElementById('step-label').textContent = n ? `Step ${n} of ${STEPS.length}` : '';
  const progress = document.getElementById('progress');
  progress.style.width = `${(n / STEPS.length) * 100}%`;
  progress.parentElement.hidden = !n; // the track under the title bar is only for the numbered steps
  onSystemChange = null;
  onLookChange = null;
  const page = { welcome: welcomeView, name: nameView, appearance: appearanceView, ai: aiView, aisettings: aiView, try: tryView, reset: resetView, resetui: resetUiView, history: historyView, http: httpView, usage: usageView, ideas: ideasView, localmodels: localModelsView, libraries: librariesView, trash: trashView, notehistory: noteHistoryView, import: importView, export: exportView, backups: backupsView, problem: problemView }[state.step]();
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

// The interface's colours and font, as on the AI panel. The core keeps only what can be read
// (panel_theme.rs); each variable comes with its value, or empty for the app's own.
function applyTheme(vars) {
  const style = document.documentElement.style;
  for (const [name, value] of vars || []) {
    if (value) style.setProperty(name, value);
    else style.removeProperty(name);
  }
}
listen('setup:theme', (e) => applyTheme(e.payload));

// ---------------------------------------------------------------- 1. welcome

function fact(title, text) {
  return h('div', {}, h('h3', {}, title), h('p', {}, text));
}

function welcomeView() {
  return h(
    'div',
    { class: 'page wide' },
    h('h1', {}, 'Notes that become whatever you need'),
    h(
      'p',
      { class: 'lead' },
      `${state.appName} is a note app whose look and features are rewritten, while you watch, by an AI that you connect. Want a Kanban board, a timer or a calmer design? Just ask for it.`,
    ),
    h(
      'div',
      { class: 'columns' },
      h(
        'div',
        { class: 'facts' },
        fact('Your notes stay on your computer', 'They live in a database on this machine. There is no account, and nothing leaves the computer unless you ask an online AI about your notes (you are asked first).'),
        fact('Describe changes, don’t code them', 'Press Ctrl+K and say what you want. Your AI edits the app’s interface in plain files and the app reloads in a blink.'),
        fact('Every change can be undone', 'Each change is saved as a version. Ctrl+Shift+Z undoes the last one, and your notes are never touched.'),
      ),
      h('div', { class: 'aside' }, h('h2', {}, 'Things people ask for'), h('div', { class: 'chips' }, EXAMPLES.map((t) => h('span', { class: 'chip' }, t)))),
    ),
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
    { class: 'page wide' },
    h('h1', {}, 'Name your app'),
    h('p', { class: 'lead' }, `${state.defaultName} is where it starts, but this app is yours to shape. Give it a name of your own.`),
    h(
      'div',
      { class: 'columns' },
      h('div', { class: 'field' }, h('label', { for: 'app-name' }, 'Name'), input),
      h(
        'div',
        { class: 'note aside', id: 'app-name-hint' },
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
    { class: 'page wide' },
    h('h1', {}, 'Choose how it looks'),
    h('p', { class: 'lead' }, 'This is the base look of the whole app. It applies as soon as you pick it.'),
    h(
      'div',
      { class: 'columns' },
      choices,
      h('div', { class: 'after-choices aside' }, h('div', { class: 'note' }, 'Just a starting point: your AI can restyle anything on top of it.'), h('div', {}, followSystem)),
    ),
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
  const page = h('div', { class: 'page wide' });
  const aName = a ? (a.model ? `${a.label} · ${a.model}` : a.label) : '';
  page.append(
    a
      ? h('div', { class: 'connected' }, h('div', {}, h('div', { class: 'title' }, `Connected to ${aName}`), h('div', { class: 'muted' }, 'You’re ready to ask about your notes or reshape your app.')))
      : h('div', { class: 'connected none' }, h('div', {}, h('div', { class: 'title' }, 'No AI connected yet'), h('div', { class: 'muted' }, 'The notes app works fine without one, but you need an AI to change it.'), linkBtn('Connect one now', () => setStep('ai')))),
    h('h1', { style: 'margin-top:36px' }, 'How to change your app'),
  );
  const how = h(
    'ol',
    { class: 'how' },
    h('li', {}, 'Press ', h('kbd', {}, 'Ctrl'), ' ', h('kbd', {}, 'K'), ' anywhere in the app (or use the AI menu).'),
    h('li', {}, 'Ask about your notes, or describe what you want to change, in plain words.'),
    h('li', {}, 'For a change, watch the app rebuild itself. Undo with ', h('kbd', {}, 'Ctrl'), ' ', h('kbd', {}, 'Shift'), ' ', h('kbd', {}, 'Z'), ' or choose Restore Version in the UI menu.'),
  );
  const examples = a
    ? h(
        'div',
        { class: 'aside' },
        h('h2', {}, 'Try one of these'),
        h('div', { class: 'chips' }, EXAMPLES.map((t) => h('button', { class: 'chip', type: 'button', onclick: () => finish(true, t) }, t))),
      )
    : null;
  page.append(a ? h('div', { class: 'columns' }, how, examples) : how);
  page.append(
    h('div', { class: 'note' }, 'Later: the AI menu has Set Up AI to switch or add an AI, and the UI menu has Tidy Up UI, which asks your AI to keep the app’s files organised once you have made many changes.'),
    h(
      'div',
      { class: 'actions' },
      linkBtn('Back', () => setStep('ai')),
      h('span', { class: 'spacer' }),
      btn('Done', () => finish(false)),
      a ? btn('Open the command bar', () => finish(true), 'primary') : '',
    ),
  );
  return page;
}

// ---------------------------------------------------------------- guarded actions

// Starting over and resetting the interface are not things to do by accident, so each takes three
// deliberate steps: type a word, click the button (which then asks to be clicked again), and click
// it again. The core checks the word as well (onboarding.rs, `confirmed`).
const CONFIRM_WORD = 'RESET';

// `words()` gives the button's `label`, what it reads once clicked (`again`) and while at work
// (`busy`), and the `warning` shown between the two clicks. `run(typed)` does the thing.
// Call `disarm()` when what the button would do changes, and `hold(true)` to turn it off for a while.
function guardedAction(words, run) {
  const status = h('div');
  let armedAt = 0; // when the first click came (0: the button has not been clicked)
  let armedTimer = null;
  let working = false;
  let held = false; // something else on the page has to finish first

  const typed = () => input.value.trim().toUpperCase() === CONFIRM_WORD;

  // The button follows what has been done so far.
  function refresh() {
    const say = words();
    go.disabled = working || held || !typed();
    go.textContent = working ? say.busy : armedAt ? say.again : say.label;
    go.classList.toggle('armed', !!armedAt && !working);
  }

  // Back to "not clicked yet": the time ran out, or the word or a choice was changed.
  function disarm() {
    clearTimeout(armedTimer);
    armedAt = 0;
    status.className = '';
    status.replaceChildren();
    refresh();
  }

  async function onGo() {
    if (working || held || !typed()) return;
    if (!armedAt) {
      armedAt = performance.now();
      armedTimer = setTimeout(disarm, ARMED_FOR_MS);
      setStatus(status, 'warn', words().warning);
      refresh();
      return;
    }
    // Hardly later than the first click (a double-click, or a held key): not a second, deliberate one.
    if (performance.now() - armedAt < SETTLE_MS) return;
    working = true;
    clearTimeout(armedTimer);
    input.disabled = true;
    refresh();
    setStatus(status, 'busy', words().busy);
    try {
      await run(input.value);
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
    id: 'confirm-word',
    placeholder: CONFIRM_WORD,
    autocomplete: 'off',
    spellcheck: 'false',
    'aria-describedby': 'confirm-word-hint',
    oninput: disarm,
    // Enter never does it: at most it moves on to the button.
    onkeydown: (e) => {
      if (e.key !== 'Enter') return;
      e.preventDefault();
      if (typed()) go.focus();
    },
  });
  // This and the word to type keep the app's own look, whatever theme the page has taken.
  const go = btn('', onGo, 'erase app-look');
  refresh();

  return {
    input,
    go,
    disarm,
    hold(on) {
      held = on;
      refresh();
    },
    ask: h(
      'div',
      { class: 'ask app-look' },
      h(
        'div',
        { class: 'field' },
        h('label', { for: 'confirm-word' }, `Type ${CONFIRM_WORD} to confirm`),
        input,
        h('div', { class: 'hint', id: 'confirm-word-hint' }, 'Then click the button, and click it once more to confirm.'),
      ),
      // Room is kept for the note that appears after the first click, so the button does not move
      // away from the pointer just before the second click.
      h('div', { class: 'confirm-note' }, status),
    ),
  };
}

// ---------------------------------------------------------------- export

/** The button that copies the notes out to ordinary files, and the line that says how it went. */
function exporter({ started, ended } = {}) {
  const status = h('div', { role: 'status' });
  const button = btn('Export my notes', async () => {
    started?.();
    button.disabled = true;
    setStatus(status, 'busy', 'Exporting…');
    try {
      const done = await call('export_notes');
      const show = linkBtn('Open the folder', () => call('show_exports').catch((e) => toast(String(e))));
      setStatus(status, 'ok', `Exported ${done.items === 1 ? '1 item' : `${done.items} items`} to ${done.folder}`, show);
    } catch (e) {
      setStatus(status, 'bad', `Not exported: ${e}`);
    }
    button.disabled = false;
    ended?.();
  });
  return { button, status };
}

// File menu, Export Notes. Nothing is written until the button is clicked.
function exportView() {
  const { button, status } = exporter();
  button.classList.add('primary');
  return h(
    'div',
    { class: 'page' },
    h('h1', {}, 'Export notes'),
    h('p', { class: 'lead' }, 'Save a copy of your notes as ordinary files that any editor can open. The notes in the app are not changed.'),
    h(
      'div',
      { class: 'facts' },
      fact('What is in it', 'One Markdown file for each note, your attached files, and items.json with every field, which File, Import Notes can bring back. The Trash and the note history are not included.'),
      fact('Where it goes', 'A new folder each time, in the exports folder inside your data folder.'),
    ),
    h('div', { class: 'export alone' }, button, status),
    h('div', { class: 'actions' }, h('span', { class: 'spacer' }), linkBtn('Back to my notes', () => call('close').catch((e) => toast(String(e))))),
  );
}

// ---------------------------------------------------------------- start over

function resetView() {
  const count = h('span', {}, 'everything else stored in the database');
  const option = (checked, title, text) => {
    const box = h('input', { type: 'checkbox', checked });
    return { box, row: h('div', {}, h('label', { class: 'check' }, box, h('span', {}, h('strong', {}, title), h('br'), h('span', { class: 'muted' }, text)))) };
  };
  const notes = option(true, 'Erase my notes', ['Permanently deletes every note, and ', count, ', along with attached files, the Trash and the note history. There is no undo. The automatic backups of your notes are deleted too; exports you made yourself stay in the data folder.']);
  const ui = option(true, 'Restore the default interface', 'Replaces the interface your AI built with the original design.');
  const past = option(
    true,
    'Forget the history of interface changes',
    'Deletes every earlier version, so UI, Restore Version starts again with only the original design. There is no undo. Left unticked, the interface you have now stays there.',
  );
  const ai = option(false, 'Disconnect my AI', 'Removes the saved AI connections and API keys, and the voice models you added, from this computer.');
  // There is no history to forget unless the interface is being replaced: the choice reads unticked
  // meanwhile, and comes back as it was.
  const forgets = () => ui.box.checked && past.box.checked;
  let pastChoice = past.box.checked;
  past.box.addEventListener('change', () => (pastChoice = past.box.checked));
  ui.box.addEventListener('change', () => {
    past.box.disabled = !ui.box.checked;
    past.box.checked = ui.box.checked && pastChoice;
  });

  // A copy to keep, offered before anything is erased.
  const { button: exportButton, status: exported } = exporter({
    started: () => {
      guard.disarm();
      guard.hold(true); // not while the notes are being copied
    },
    ended: () => guard.hold(false),
  });
  notes.row.append(
    h(
      'div',
      { class: 'export' },
      exportButton,
      h('div', { class: 'hint' }, 'Saves a copy of your notes and attached files as ordinary files, which starting over leaves alone. File, Import Notes brings them back. The Trash and the note history are not included.'),
      exported,
    ),
  );

  const guard = guardedAction(
    () => {
      // Whatever is deleted for good is named, so that agreeing to it is agreeing to that.
      const erased = [notes.box.checked && 'your notes', forgets() && 'the history of interface changes'].filter(Boolean).join(' and ');
      const what = erased ? 'erase and start over' : 'start over';
      return {
        label: what[0].toUpperCase() + what.slice(1),
        again: `Click again to ${what}`,
        busy: 'Starting over…',
        warning: `Click the button again within 5 seconds to ${erased ? `erase ${erased} and start over` : 'start over'}. Nothing has changed yet.`,
      };
    },
    // The core sends us to the welcome screen.
    async (confirm) => {
      exportButton.disabled = true;
      try {
        await call('start_over', { confirm, erase_notes: notes.box.checked, reset_ui: ui.box.checked, forget_history: forgets(), forget_ai: ai.box.checked });
      } catch (e) {
        exportButton.disabled = false;
        throw e;
      }
    },
  );
  // A changed choice is a different thing to agree to.
  for (const { box } of [notes, ui, past, ai]) box.addEventListener('change', guard.disarm);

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
    h('div', { class: 'facts' }, notes.row, ui.row, past.row, ai.row),
    h('div', { class: 'note' }, 'Either way, the welcome screens show again and the appearance goes back to following your system.'),
    guard.ask,
    h('div', { class: 'actions' }, linkBtn('Cancel', () => call('close').catch((e) => toast(String(e)))), h('span', { class: 'spacer' }), guard.go),
  );
}

// ---------------------------------------------------------------- reset the interface

// "UI, Reset to Default UI".
function resetUiView() {
  const guard = guardedAction(
    () => ({
      label: 'Reset the interface',
      again: 'Click again to reset the interface',
      busy: 'Resetting…',
      warning: 'Click the button again within 5 seconds to replace the interface. Nothing has changed yet.',
    }),
    async (confirm) => {
      await call('reset_ui', { confirm });
      await call('close'); // back to the notes, which now load the default interface
    },
  );
  queueMicrotask(() => guard.input.focus()); // the page is attached by the time this runs

  return h(
    'div',
    { class: 'page' },
    h('h1', {}, 'Reset to the default interface'),
    h('p', { class: 'lead' }, 'This replaces the interface your AI built with the original design. Every feature, layout and style it added will be gone from view.'),
    h(
      'div',
      { class: 'facts' },
      fact('Your notes are not touched', 'Only the interface changes. The notes, and everything else stored in the app, stay as they are.'),
      fact('The interface you have now is kept as a version', 'It stays in the list under UI, Restore Version, so it can be brought back. View All Changes, at the end of that list, shows every version.'),
    ),
    guard.ask,
    h('div', { class: 'actions' }, linkBtn('Cancel', () => call('close').catch((e) => toast(String(e)))), h('span', { class: 'spacer' }), guard.go),
  );
}

// ---------------------------------------------------------------- a problem

// A settings file could not be read (at startup) or written (from a menu), or an undo or a restore
// failed. The core says what happened; the page only shows it and leads on.
function problemView() {
  const onwards = () => (state.firstRun ? setStep('welcome') : call('close').catch((e) => toast(String(e))));
  return h(
    'div',
    { class: 'page' },
    h('h1', {}, state.problemHeading || 'There is a problem with your settings'),
    ...state.problem.split('\n\n').map((text) => h('p', { class: 'lead' }, text)),
    h(
      'div',
      { class: 'actions' },
      btn('Open data folder', () => invoke('menu_action', { id: 'file.open_data' }).catch((e) => toast(String(e)))),
      h('span', { class: 'spacer' }),
      btn(state.firstRun ? 'Continue' : 'Back to my notes', onwards, 'primary'),
    ),
  );
}

// ---------------------------------------------------------------- all changes

// The commit message of each version starts with a tag saying where it came from.
const VERSION_KINDS = { agent: 'AI change', manual: 'Edited by hand', restore: 'Restored', reset: 'Reset', auto: 'Automatic snapshot', library: 'Library', update: 'App update' };

function describeVersion(v) {
  const m = /^\[([a-z]+)\]\s*(.*)$/.exec(v.summary || '');
  return { kind: m ? VERSION_KINDS[m[1]] || '' : '', title: (m ? m[2] : v.summary) || 'Untitled change' };
}

// UI menu, Restore Version, View All Changes: every version of the interface, newest first, each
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

  function row(v) {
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
        h('div', { class: 'grow' }, h('div', { class: 'title' }, title, v.current ? h('span', { class: 'badge ok' }, 'current') : null, v.undone ? h('span', { class: 'badge' }, 'undone') : null), h('div', { class: 'detail' }, detail)),
        v.current ? null : button,
      ),
    );
  }

  async function load() {
    try {
      const { versions, more } = await call('history');
      const rows = versions.length ? versions.map(row) : [h('p', { class: 'muted' }, 'No versions yet.')];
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
    h('p', { class: 'lead' }, 'Every version of the interface, newest first, including any you undid. Restoring one deletes nothing: it is saved as a new version, so you can undo that too. Your notes are never touched.'),
    status,
    list,
    h('div', { class: 'actions' }, h('span', { class: 'spacer' }), btn('Back to my notes', () => call('close').catch((e) => toast(String(e))), 'primary')),
  );
}

// ---------------------------------------------------------------- HTTP endpoint and token

// AI menu, HTTP Endpoint and Token: what another AI tool on this computer needs to reach the app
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

// Help, App Size and Usage: how much memory and processor the app is using, by part, and how much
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
    const memory = [];
    const disk = [];
    if (u.memory) {
      const cpu = (id) => formatShare(shares[id]);
      const known = Object.values(shares);
      memory.push(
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
      memory.push(h('div', { class: 'note' }, 'Memory use can only be read on Windows.'));
    }
    const notes = `${u.disk.notes} ${u.disk.notes === 1 ? 'note' : 'notes'}`;
    disk.push(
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
    body.replaceChildren(h('div', { class: 'columns even' }, h('div', {}, memory), h('div', { class: 'aside' }, disk)));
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
    { class: 'page wide' },
    h('h1', {}, 'App size and usage'),
    h('p', { class: 'lead' }, 'How much memory and processor this app is using, and how much space it takes on disk. It grows as you ask the AI to build more.'),
    status,
    body,
    actions,
  );
}

// ---------------------------------------------------------------- ideas to build

// Help, Ideas to Build: things the app could become that it is not yet. Each is a change to the
// interface, so each can be built by describing it to the AI, or by someone writing it by hand.
//
// A fixed list: add an entry to add an idea (the end-to-end test counts them). An entry is
// [title, what it is, the prompt to give the AI]. The prompt is written as the user would say it,
// a few sentences in plain words, and is only ever copied, or put in the AI panel's text box for
// them to read, change and send: nothing here sends it. It asks only for what the notes page can
// do (the fields of a note, files attached to a note, reminders), not for what only the core can
// reach, such as the note history or the version history of the interface.
const IDEAS = [
  [
    'Markdown, with or without a preview',
    'Write notes in Markdown with a live preview beside the editor, or turn the preview off and work in plain text. One switch decides which, per note or for all of them.',
    'Add Markdown to my notes. Show a live preview beside the editor, with a switch above the note to turn the preview off and write in plain text, and remember my choice for each note. Support headings, bold and italic, lists, quotes and code blocks.',
  ],
  [
    'A tier list',
    'Rank anything into tiers from S down to D. The items of a note become cards that you drag between the tier rows, and the tiers are kept with the note.',
    'Add a tier list maker. A note can be turned into a tier list: each line of the note becomes a card, and I can drag the cards between rows labelled S, A, B, C and D. Save which tier each card is in with the note, and let me rename the tiers.',
  ],
  [
    'Diff and snapshot time machine',
    'Show how a single note evolved across Git snapshots. Scrub through its structural changes, from a rough brain dump to a clean outline or an interactive widget.',
    'Add a time machine to each note. Save a snapshot of the note’s text in its fields whenever I stop typing for a while, and keep the last 20. Then add a Time machine button that opens a slider to scrub from the oldest snapshot to the newest, showing the text at that point with what was added and removed since the one before.',
  ],
  [
    'Spaced-repetition deck',
    'Highlight key concepts, vocabulary or technical takeaways inside a study note and morph the layout into an interactive flashcard drill. What you missed is tracked in the note’s JSON metadata.',
    'Add flashcards to study notes. A line written as "Q: question" followed by "A: answer" is a card. Add a Study button that turns the note into a drill: show the question, let me reveal the answer, then record whether I got it right. Show missed cards again sooner, and keep the results in the note’s fields.',
  ],
  [
    'A photo wall and media players',
    'Notes can already hold files. Have every picture across your notes laid out as a gallery, play attached recordings and videos in place, or draw on a screenshot and keep the result with the note.',
    'Add a Gallery screen that shows every picture attached to any of my notes as a grid, where clicking a picture opens its note. In a note, play attached audio and video files in place instead of only listing them.',
  ],
  [
    'Decision matrix and trade-off grid',
    'Drop in the raw pros, cons and constraints of a choice, such as comparing hardware specs or project architectures, and let the interface morph into a weighted scoring grid. Sliders test different priorities.',
    'Add a decision matrix. In a note, let me list the options to compare as columns and the criteria as rows, give each criterion a weight with a slider, and score each option. Show the weighted totals live, highlight the best one, and save everything with the note.',
  ],
  [
    'Whiteboard scratch pad',
    'A freehand canvas for quick sketches and rough diagrams, kept next to your notes and saved with the note it belongs to.',
    'Add a whiteboard to each note. A Sketch button opens a freehand canvas with a pen, an eraser, a few colours and undo. Save the drawing as a picture attached to the note, show it in the note, and let me reopen it to keep drawing.',
  ],
  [
    'Reminders and a focus timer',
    'Give a note a date and time and get a desktop notification when it comes, or run a Pomodoro timer that tells you when to take a break. The app can already send the notifications while it is open, and shows the ones you missed the next time you start it.',
    'Let me set a reminder on any note with a date and time picker, and show the upcoming ones at the top of the list. Also add a Pomodoro timer to the header: 25 minutes of work, then 5 of break, with start, pause and reset, and a desktop notification when each period ends.',
  ],
  [
    'An archive',
    'Put finished notes out of the way without deleting them: an Archive button on a note, and an Archive tab where you can bring it back. The app can already mark a note as archived.',
    'Add an archive. Give each note an Archive button that takes it out of the main list, and add an Archive tab that lists archived notes with a Restore button on each. Keep archived notes out of the main list, but let search include them when I ask.',
  ],
  [
    'A Kanban board',
    'See your tasks as columns, such as To do, Doing and Done, and drag a card from one to the next. A note’s column is a field on the note, so the same notes can still be read as a plain list.',
    'Add a Kanban board view with the columns To do, Doing and Done. Every note gets a status, shown as a card I can drag between columns, and each column has a button that adds a new card. Add a tab to switch between the board and the normal list, and keep the status in the note’s fields.',
  ],
  [
    'Checklists and a to-do roll-up',
    'Tick boxes written right into a note, and one screen that gathers every unticked item from every note, so nothing you jotted down gets lost in a long note.',
    'Make checklists work in my notes. A line that starts with "- [ ]" becomes a tick box I can click, and ticking it changes the text to "- [x]". Show "3 of 5 done" on the note in the list. Add a To-do screen that collects every unticked item from all my notes, each linking back to its note.',
  ],
  [
    'Links between notes, and a map of them',
    'Type a note’s title in double square brackets to link to it, see which notes point at the one you are reading, and open a map that draws your notes as dots joined by their links.',
    'Let me link notes together by typing [[ and then another note’s title, with a list of suggestions as I type. Show a link as something I can click, and show a "Linked from" list under each note of the notes that point at it. If the title does not exist yet, clicking the link creates that note. Then add a Map screen that draws my notes as dots joined by their links.',
  ],
  [
    'Tags and folders',
    'Sort a growing pile of notes in the way that suits you: write #tags anywhere and filter by them, or file notes into folders that you can open and close.',
    'Add tags and folders. Let me type #tags anywhere in a note, list them in a sidebar with a count each, and filter the notes by clicking one. Also let me create, rename and collapse folders, and move a note into one by dragging it. Keep both in the notes’ fields, not in the text.',
  ],
  [
    'Pinned notes and a home screen',
    'Keep the notes you use most at the top, and start on a page that shows what matters today: the pinned notes, what you edited last, and the reminders coming up.',
    'Let me pin notes with a Pin button on each note, and keep pinned notes at the top of the list. Add a Home screen that opens first and shows my pinned notes, the ones I edited most recently and my upcoming reminders, with a Home button to get back to it.',
  ],
  [
    'A calendar and a daily journal',
    'A month grid that shows which days you wrote something, and a Today button that opens, or starts, the note for today. Good for a journal, a log or a daily to-do list.',
    'Add a Calendar screen: a month grid where each day shows how many notes I wrote that day, and clicking a day lists them. Add a Today button that opens today’s note, and creates it with the date as its title and a short template if it does not exist yet.',
  ],
  [
    'A quick switcher',
    'Press a key, type a few letters and jump to any note, without reaching for the mouse. The same box can run the app’s own commands.',
    'Add a quick switcher that opens with Ctrl+P: a small box where I type part of a title or words from the text, with matches shown as I type, the arrow keys to move and Enter to open the note. In the same box, let me run commands such as "New note" and the names of the screens this app has.',
  ],
  [
    'Note templates',
    'Start a new note from a ready-made outline, such as meeting notes, a weekly review or a project plan, and save your own favourites as templates.',
    'Add note templates. When I make a new note, offer a short list of starting points: Blank, Meeting notes, Weekly review, Project plan and Reading notes, each with sensible headings. Let me save any note as a new template of my own, and rename or delete the ones I made.',
  ],
  [
    'Your own kinds of note',
    'Not everything is a plain note. Define a kind such as a book, a recipe or a contact, choose the fields it has, and get a small form for them above the text and a list of just that kind.',
    'Let me create my own kinds of note, such as Book, Recipe or Contact. For each kind I choose the fields it has (for a book: author, rating and status), and a note of that kind shows a form for them above its text and appears in a list of its own. Start with a Book kind.',
  ],
  [
    'Writing mode with a word goal',
    'Hide everything except the words in front of you, with a live count and a goal for the day, so a long piece of writing gets finished.',
    'Add a Writing mode button that hides everything except the text of the current note, in a centred column that is comfortable to read, with a live word count. Let me set a word goal for the note and show my progress as a thin bar. Esc brings back the normal view.',
  ],
  [
    'Charts of your notes',
    'See how much you write and what you write about: notes per week, your longest streak of days with a note, and the tags or kinds you use most. A chart library can be added under UI, Libraries.',
    'Add a Stats screen with charts about my notes: how many I wrote each week, my longest streak of days in a row with a note, and the kinds or tags I use most. If I have added a chart library under UI, Libraries, use it. If not, draw simple charts with SVG.',
  ],
  [
    'Dictation, with your own Whisper',
    'Talk instead of typing. A microphone button records you and puts the words into the note, using a Whisper model that runs on your computer, so your voice never leaves it. Add the model first under AI, Local Models.',
    'Add a microphone button to the note editor so I can dictate. Click it to start recording and click again to stop, then put the words where my cursor is in the note. Use notesApi.transcribe, which uses the Whisper model I set up under AI, Local Models: appStatus.get() says in its voice field whether I have one. If I have not, show the button disabled, with a tooltip that says how to add one. Show Listening while it records and Writing it down while it works, and never keep the recording.',
  ],
  [
    'Read aloud, in a voice you choose',
    'A button that reads a note to you in a natural voice that runs on your computer, so your notes never leave it. Choose the voice under AI, Local Models, and add the model first.',
    'Add a Read aloud button to the note editor. Click it to hear the open note read aloud, and click again to stop. Use notesApi.speak, which uses the voice I set up under AI, Local Models: appStatus.get() says in its speech field whether I have one. If I have not, show the button disabled, with a tooltip that says how to add one. Read the note in pieces (a paragraph at a time, with the first piece short so sound starts quickly), asking for the next piece while the current one plays, and leave out Markdown marks and links. If notesApi.speechVoices() lists more than one voice, put a small voice picker next to the button and remember my choice. Never use the browser speechSynthesis.',
  ],
];

// The prompt goes to the clipboard, so it can be pasted into the AI panel (or anywhere else).
function copyText(text) {
  return navigator.clipboard.writeText(text).then(
    () => toast('Copied'),
    () => toast('Couldn’t copy it. Select the text and copy it by hand.'),
  );
}

// One idea: what it is, then the prompt for it, and two words to use the prompt. "Use in AI panel"
// leaves this screen and opens the panel with the prompt in its text box, not sent, so the
// user can change it first (the same way the examples on the welcome page work).
function idea([title, text, prompt]) {
  const word = (label, onclick) => h('button', { class: 'btn small', type: 'button', 'aria-label': `${label}: ${title}`, onclick }, label);
  return h(
    'div',
    {},
    h('h3', {}, title),
    h('p', {}, text),
    h(
      'div',
      { class: 'idea-prompt', role: 'group', 'aria-label': `Prompt for ${title}` },
      h('p', { class: 'prompt-text' }, prompt),
      h('div', { class: 'prompt-actions' }, word('Copy prompt', () => copyText(prompt)), word('Use in AI panel', () => finish(true, prompt))),
    ),
  );
}

function ideasView() {
  return h(
    'div',
    { class: 'page wide' },
    h('h1', {}, 'Ideas to build'),
    h(
      'p',
      { class: 'lead' },
      `Things ${state.appName} could do that it doesn’t yet. Each one is a change to the interface, and each comes with a prompt for your AI. Copy it and paste it into the AI panel, or use it there in one click, change anything you like, then send it. Or build the idea yourself.`,
    ),
    h('div', { class: 'facts pairs' }, IDEAS.map(idea)),
    h('div', { class: 'actions' }, h('span', { class: 'spacer' }), btn('Back to my notes', () => call('close').catch((e) => toast(String(e))), 'primary')),
  );
}

// ---------------------------------------------------------------- local models

// AI, Local Models: the models that run on this computer. A language model through Ollama, step by
// step, with where each step stands now (it asks the core for nothing new: it looks, tests and saves
// the way "connect an AI" does), a voice model (Whisper) for speech to text, which is in
// voice-connect.js, and a voice for reading aloud (text to speech), which is in speech-connect.js. The
// two have operations of their own.

const OLLAMA_DOWNLOAD = 'https://ollama.com/download';
const OLLAMA_MODELS = 'https://ollama.com/search?c=tools'; // both are on the core's list of pages it may open
// Models to suggest: the command, who it suits, the download size (from ollama.com, December 2026).
// Newer ones will come: change them here.
const OLLAMA_SUGGESTIONS = [
  ['ollama pull qwen3.5:4b', 'Small, for a laptop without a graphics card', '3.3 GB'],
  ['ollama pull qwen3.5:9b', 'Medium, a good place to start', '6.6 GB'],
  ['ollama pull qwen3.5:27b', 'Large, for a strong graphics card and plenty of memory', '17 GB'],
];

// Set while the screen is showing: draws it again where it is, without jumping back to the top.
let refreshOllama = null;
const ollamaAi = window.AiConnect.create({
  call,
  rerender: () => refreshOllama?.(),
  onConnected: () => {
    toast('Ollama is your AI now');
    refreshOllama?.();
  },
});

function localModelsView() {
  const voiceSetup = window.VoiceConnect.create({ call, copyText });
  const speechSetup = window.SpeechConnect.create({ call, copyText });
  const status = h('div');
  const body = h('div', { id: 'ollama-steps' }, h('div', { class: 'skeleton' }), h('div', { class: 'skeleton' }), h('div', { class: 'skeleton' }));
  const back = () => call('close').catch((e) => toast(String(e)));
  const open = (url) => call('open_external', { url }).catch((e) => toast(String(e)));
  const checkAgain = linkBtn('Check again', () => load());
  const actions = h('div', { class: 'actions' }, checkAgain, h('span', { class: 'spacer' }), btn('Back to my notes', back, 'primary'));

  const badge = (kind, text) => h('span', { class: `badge ${kind}` }, text);
  const part = (title, mark, ...content) =>
    h('div', { class: 'panel found' }, h('div', { class: 'row' }, h('div', { class: 'grow' }, h('div', { class: 'title' }, title, mark))), ...content);
  const text = (...content) => h('div', { class: 'extra muted' }, ...content);
  const suggestion = ([command, suits, size]) =>
    h(
      'div',
      { class: 'extra row' },
      h('div', { class: 'grow' }, h('code', {}, command), h('div', { class: 'muted small' }, `${suits}. ${size} to download.`)),
      btn('Copy', () => copyText(command), 'small'),
    );

  function draw(found, overview) {
    const server = found.ollama || {};
    const installed = server.installed || server.running; // just installed, it may not be on our PATH yet
    const models = server.models || [];
    const local = models.filter((m) => !m.cloud);
    const inUse = overview.providers.find((p) => p.active && p.protocol === 'ollama');
    const inUseIsCloud = !!inUse && models.some((m) => m.cloud && m.name === inUse.model);

    body.replaceChildren(
      part(
        '1. Install Ollama',
        installed ? badge('ok', 'installed') : badge('warn', 'not found'),
        installed ? null : text('It installs like any other program. Then come back here.'),
        installed ? null : h('div', { class: 'extra' }, btn('Download Ollama', () => open(OLLAMA_DOWNLOAD), 'small primary')),
      ),
      part(
        '2. Start Ollama',
        server.running ? badge('ok', 'running') : badge('warn', 'not running'),
        server.running ? null : text('Open the Ollama app (on Linux, run ', h('code', {}, 'ollama serve'), '), then Check again.'),
      ),
      part(
        '3. Download a model',
        // Without a running server there is no telling what is installed.
        server.running ? (local.length ? badge('ok', `${local.length} on this computer`) : badge('warn', 'none yet')) : null,
        text('Run one of these in a terminal, then Check again. Bigger models do better work, but need more memory and answer more slowly. Small ones struggle with bigger changes to the interface.'),
        OLLAMA_SUGGESTIONS.map(suggestion),
        h('div', { class: 'extra' }, linkBtn('See all models that can use tools', () => open(OLLAMA_MODELS))),
      ),
      part(
        `4. Use it in ${state.appName}`,
        inUse ? (inUseIsCloud ? badge('warn', 'in use, not on this computer') : badge('ok', 'in use')) : null,
        inUse ? text(inUseIsCloud ? `${inUse.model} runs on Ollama’s servers. Pick a model below to keep things here.` : `Your AI is ${inUse.model}.`) : null,
        local.length ? ollamaAi.ollamaPicker({ ...server, models: local }, inUse?.model) : text('Finish the steps above first.'),
      ),
      h(
        'div',
        { class: 'note' },
        'A model on this computer is free to use, and what you send it stays here. Ollama also offers models that run on its own servers, with names ending in “cloud”. Those aren’t private, so they aren’t listed here.',
      ),
    );

    actions.replaceChildren(
      checkAgain,
      h('span', { class: 'spacer' }),
      ...(inUse ? [linkBtn('Back to my notes', back), btn('Open the AI panel', () => finish(true), 'primary')] : [btn('Back to my notes', back, 'primary')]),
    );
  }

  async function load() {
    checkAgain.disabled = true;
    voiceSetup.load(); // looks on its own, and says on its own if it can't
    speechSetup.load();
    try {
      const [found, overview] = await Promise.all([call('detect'), ollamaAi.load()]);
      status.className = '';
      status.replaceChildren();
      draw(found, overview);
    } catch (e) {
      body.replaceChildren();
      setStatus(status, 'bad', `Couldn’t check for Ollama: ${e}`);
    }
    checkAgain.disabled = false;
  }

  refreshOllama = load;
  stopView = () => {
    refreshOllama = null;
  };
  load();

  // Narrow: one column, in this order. Wide: the language model on the left, the two voice models
  // (the audio ones) on the right, side by side.
  return h(
    'div',
    { class: 'page wide' },
    h('h1', {}, 'Local models'),
    h('p', { class: 'lead' }, 'Models that run on your own computer: one to answer you, one to listen to you and one to read to you. What you write, say and have read aloud stays here, and they cost nothing to use.'),
    h(
      'div',
      { class: 'columns even sections' },
      h(
        'div',
        {},
        h('h2', {}, 'Language model: Ollama'),
        h('p', { class: 'muted' }, `Ollama runs AI models on your own computer. ${state.appName} can use one to change its interface and answer questions about your notes.`),
        status,
        body,
      ),
      h('div', { class: 'aside' }, h('h2', {}, 'Voice: speech to text'), voiceSetup.view, h('h2', {}, 'Voice: reading aloud (text to speech)'), speechSetup.view),
    ),
    actions,
  );
}

// ---------------------------------------------------------------- libraries

// UI menu, Libraries: code libraries from npm for the AI to use. The core does the downloading, and
// only for this screen (libraries.rs). What a package says about itself was written by a stranger:
// it is only ever inserted as text.
const FEW_DOWNLOADS = 1000; // a week
const NEW_PACKAGE_DAYS = 90;
const NEW_VERSION_DAYS = 3; // a tampered release does its harm before anyone has noticed it
const youngerThan = (iso, days) => Date.now() - new Date(iso) < days * 86400000;

const day = (iso) => {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? '' : d.toLocaleDateString(undefined, { dateStyle: 'medium' });
};
const problemLine = (a) => h('p', { class: 'status bad' }, `Known security problem (${a.severity}): ${a.title}`);
const UNCHECKED = 'Known security problems could not be checked.';

function librariesView() {
  const lookStatus = h('div');
  const found = h('div'); // the package that was looked up
  const listStatus = h('div');
  const list = h('div', {}, h('div', { class: 'skeleton' }));
  const input = h('input', { class: 'big', placeholder: 'Package name', autocomplete: 'off', spellcheck: 'false', 'aria-label': 'Package name' });
  const look = h('button', { class: 'btn', type: 'submit' }, 'Look up');
  let have = { libraries: [], other_files: [] };
  let updates = new Map(); // name -> what "Check for updates" found

  const clear = (el) => {
    el.className = '';
    el.replaceChildren();
  };

  async function lookUp(name) {
    if (!name) return;
    input.value = name;
    look.disabled = true;
    found.replaceChildren();
    setStatus(lookStatus, 'busy', `Looking up ${name} on npm…`);
    try {
      found.replaceChildren(card(await call('library_lookup', { name })));
      clear(lookStatus);
      found.scrollIntoView({ block: 'nearest' });
    } catch (e) {
      setStatus(lookStatus, 'bad', String(e));
    }
    look.disabled = false;
  }

  function card(info) {
    const facts = [
      info.publisher && `Published by ${info.publisher}`,
      info.released && `this version ${day(info.released)}`,
      info.first_released && `on npm since ${day(info.first_released)}`,
      info.weekly_downloads != null && `${info.weekly_downloads.toLocaleString()} downloads last week`,
      info.license && `${info.license} licence`,
    ].filter(Boolean).join(' · ');
    const warnings = [];
    if (info.weekly_downloads != null && info.weekly_downloads < FEW_DOWNLOADS) warnings.push('Few people use this. Check that the name is exactly the one you meant.');
    if (youngerThan(info.first_released, NEW_PACKAGE_DAYS)) warnings.push('This package is new on npm.');
    if (youngerThan(info.released, NEW_VERSION_DAYS)) warnings.push('This version came out in the last few days. Tampered releases are often caught within days, so waiting is safer.');
    if (info.advisories == null) warnings.push(UNCHECKED);
    const same = info.installed === info.version;
    const add = btn(info.installed ? `Change to ${info.version}` : `Add ${info.name} ${info.version}`, () => addIt(info, add), 'primary');
    return h(
      'div',
      // It asks the user to let a stranger's code in, so it keeps the app's own look.
      { class: 'panel found ask app-look' },
      h('h3', {}, `${info.name} ${info.version}`),
      info.description ? h('p', {}, info.description) : null,
      h('p', { class: 'hint' }, facts),
      (info.advisories || []).map(problemLine),
      warnings.map((w) => h('p', { class: 'status warn' }, w)),
      info.problem ? h('p', { class: 'status bad' }, `This one can’t be added: ${info.problem}.`) : null,
      same ? h('p', { class: 'status ok' }, 'This version is already in your app.') : null,
      info.problem || same
        ? null
        : [
            h('p', { class: 'hint' }, `Adds ${info.files.length} ${info.files.length === 1 ? 'file' : 'files'} (${formatBytes(info.bytes)}).`),
            h('div', { class: 'note' }, 'A library runs inside your app, where it can read and change your notes. The app keeps it off the internet. Add only ones you trust.'),
            h('div', { class: 'inline' }, add, linkBtn('Cancel', () => found.replaceChildren())),
          ],
    );
  }

  async function addIt(info, button) {
    button.disabled = true;
    setStatus(lookStatus, 'busy', 'Adding…');
    try {
      have = await call('library_add', { name: info.name, version: info.version });
      updates.delete(info.name);
      found.replaceChildren();
      input.value = '';
      setStatus(lookStatus, 'ok', `Added ${info.name} ${info.version}. Now ask your AI to use it.`);
      draw();
    } catch (e) {
      setStatus(lookStatus, 'bad', String(e));
      button.disabled = false;
    }
  }

  async function removeIt(library, button) {
    button.disabled = true;
    try {
      have = await call('library_remove', { name: library.name });
      updates.delete(library.name);
      setStatus(listStatus, 'ok', `Removed ${library.name}. UI, Revert Last UI Change brings it back.`);
      draw();
    } catch (e) {
      setStatus(listStatus, 'bad', String(e));
      button.disabled = false;
    }
  }

  function row(l) {
    const u = updates.get(l.name);
    const newer = u?.latest && u.latest !== l.version;
    const badge = !u?.latest ? null : h('span', { class: `badge ${newer ? 'warn' : 'ok'}` }, newer ? `${u.latest} is out` : 'up to date');
    const remove = btn('Remove', () => removeIt(l, remove), 'small danger');
    return h(
      'div',
      { class: 'panel library' },
      h(
        'div',
        { class: 'row' },
        h(
          'div',
          { class: 'grow' },
          h('div', { class: 'title' }, `${l.name} ${l.version}`, badge),
          h('div', { class: 'detail', title: l.entry }, `Added ${day(l.added_at)} · ${formatBytes(l.bytes)} · ${l.entry}`),
        ),
        newer ? btn('Update…', () => lookUp(l.name), 'small primary') : null,
        remove,
      ),
      l.changed ? h('p', { class: 'status bad' }, 'Its files have changed since you added it. Unless you changed them, add it again to put it right.') : null,
      u?.error ? h('p', { class: 'status warn' }, `Couldn’t check: ${u.error}`) : null,
      (u?.advisories || []).map(problemLine),
      u && u.advisories == null ? h('p', { class: 'status warn' }, UNCHECKED) : null,
    );
  }

  const check = btn('Check for updates', async () => {
    check.disabled = true;
    setStatus(listStatus, 'busy', 'Asking npm…');
    try {
      const results = await call('library_updates');
      updates = new Map(results.map((u) => [u.name, u]));
      const newer = results.filter((u) => u.latest && u.latest !== u.current).length;
      if (results.some((u) => !u.latest)) setStatus(listStatus, 'warn', 'Some libraries couldn’t be checked.');
      else setStatus(listStatus, 'ok', newer ? `${newer} ${newer === 1 ? 'library has' : 'libraries have'} a newer version.` : 'Everything is up to date.');
      draw();
    } catch (e) {
      setStatus(listStatus, 'bad', String(e));
    }
    check.disabled = false;
  });

  function draw() {
    const { libraries, other_files: others } = have;
    list.replaceChildren(
      ...(libraries.length ? libraries.map(row) : [h('p', { class: 'muted' }, 'None added yet.')]),
      ...(libraries.length ? [h('p', {}, check)] : []),
      ...(others.length
        ? [
            h('h2', {}, 'Other files in vendor'),
            h('p', { class: 'hint' }, 'These did not come from this screen: you, your AI or another program put them there.'),
            ...others.map((path) => h('div', { class: 'panel' }, h('code', {}, path))),
          ]
        : []),
    );
  }

  call('libraries').then(
    (answer) => {
      have = answer;
      draw();
    },
    (e) => {
      list.replaceChildren();
      setStatus(listStatus, 'bad', `Couldn’t load the libraries: ${e}`);
    },
  );

  return h(
    'div',
    { class: 'page wide' },
    h('h1', {}, 'Libraries'),
    h('p', { class: 'lead' }, `Add a code library, such as three.js for 3D graphics, for your AI to use. ${state.appName} fetches it from npm, a public collection, only when you ask here.`),
    h(
      'div',
      { class: 'columns even' },
      h(
        'div',
        {},
        h(
          'form',
          {
            class: 'inline',
            onsubmit: (e) => {
              e.preventDefault();
              lookUp(input.value.trim());
            },
          },
          input,
          look,
        ),
        h('p', { class: 'hint' }, 'The name as npm spells it, such as three or chart.js. Not every library works: it has to run in a browser as it comes.'),
        lookStatus,
        found,
      ),
      h('div', { class: 'aside' }, h('h2', {}, 'In your app'), listStatus, list),
    ),
    h('div', { class: 'actions' }, h('span', { class: 'spacer' }), btn('Back to my notes', () => call('close').catch((e) => toast(String(e))), 'primary')),
  );
}

// ---------------------------------------------------------------- trash and note history

/** A date and time, in the way this computer writes them. */
const when = (iso) => {
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? iso : date.toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });
};

const oneLine = (text) => text.replace(/\s+/g, ' ').trim().slice(0, 100);

const backToNotes = () => btn('Back to my notes', () => call('close').catch((e) => toast(String(e))), 'primary');

function trashView() {
  const status = h('div');
  const list = h('div', {}, h('div', { class: 'skeleton' }), h('div', { class: 'skeleton' }));
  const footer = h('div', { class: 'actions' });

  async function act(op, args, done) {
    try {
      await call(op, args);
      status.className = '';
      status.replaceChildren();
      if (done) toast(done);
    } catch (e) {
      setStatus(status, 'bad', String(e));
    }
    await load();
  }

  const row = (entry) =>
    h(
      'div',
      { class: 'panel' },
      h(
        'div',
        { class: 'row' },
        h(
          'div',
          { class: 'grow' },
          h('div', { class: 'title' }, entry.title.trim() || 'Untitled', entry.kind === 'note' ? null : h('span', { class: 'badge' }, entry.kind)),
          h('div', { class: 'detail' }, oneLine(entry.preview)),
          h('div', { class: 'muted small' }, `Deleted ${when(entry.deleted_at)}`),
        ),
        btn('Restore', () => act('trash_restore', { key: entry.key }, 'Restored to your notes'), 'small primary'),
        twiceBtn('Delete forever', 'Click again', () => act('trash_delete', { key: entry.key })),
      ),
    );

  async function load() {
    try {
      const { entries, total } = await call('trash');
      list.replaceChildren(
        ...(entries.length ? entries.map(row) : [h('p', { class: 'muted' }, 'The Trash is empty.')]),
        ...(total > entries.length ? [h('p', { class: 'hint' }, `Showing the ${entries.length} most recently deleted of ${total}.`)] : []),
      );
      footer.replaceChildren(
        entries.length ? twiceBtn('Empty Trash', 'Click again to delete everything in it', () => act('trash_empty')) : '',
        h('span', { class: 'spacer' }),
        backToNotes(),
      );
    } catch (e) {
      list.replaceChildren();
      setStatus(status, 'bad', `Couldn’t open the Trash: ${e}`);
      footer.replaceChildren(h('span', { class: 'spacer' }), backToNotes());
    }
  }
  load();

  return h(
    'div',
    { class: 'page' },
    h('h1', {}, 'Trash'),
    h('p', { class: 'lead' }, 'Deleted notes stay here until you remove them. The interface your AI builds can move notes here, but it can’t empty the Trash.'),
    status,
    list,
    h('div', { class: 'note' }, 'A note you delete forever can still be in the backups, and in the copies a restore makes, until newer ones replace them.'),
    footer,
  );
}

function noteHistoryView() {
  const status = h('div');
  const title = h('h1', {}, 'Note history');
  const lead = h('p', { class: 'lead' });
  const list = h('div', {}, h('div', { class: 'skeleton' }), h('div', { class: 'skeleton' }));
  const left = h('span');

  const show = (id) => {
    state.historyNote = id;
    render();
  };

  async function restore(key) {
    try {
      await call('note_restore', { key });
      toast('Restored. The text you had is the newest version below.');
      await loadNote();
    } catch (e) {
      setStatus(status, 'bad', String(e));
    }
  }

  const version = (v) =>
    h(
      'div',
      { class: 'panel' },
      h(
        'div',
        { class: 'row' },
        h('div', { class: 'grow' }, h('div', { class: 'title' }, `As it was ${when(v.edited_at)}`)),
        twiceBtn('Restore', 'Click again to restore', () => restore(v.key), 'small primary'),
      ),
      h('pre', { class: 'version-text' }, `${v.title.trim() || 'Untitled'}\n\n${v.body}${v.more ? ' …' : ''}`),
      v.fields ? h('div', { class: 'muted small' }, `Fields: ${v.fields}`) : null,
    );

  async function loadNote() {
    const note = await call('note_versions', { id: state.historyNote });
    title.textContent = note ? note.title.trim() || 'Untitled' : 'Note history';
    lead.textContent = 'Restoring brings back the title and text as they were. What the note holds now is kept as a version too.';
    const versions = note?.versions ?? [];
    list.replaceChildren(
      ...(versions.length
        ? versions.map(version)
        : [h('p', { class: 'muted' }, note ? 'No earlier versions of this note yet.' : 'That note is gone. If you deleted it, look in File, Trash.')]),
    );
    left.replaceChildren(linkBtn('All notes', () => show(null)));
  }

  async function loadList() {
    lead.textContent = 'The app puts earlier versions of a note aside as you edit it, and before a change that removes much of it.';
    const notes = await call('history_notes');
    list.className = 'grid'; // rows the width of the column, as when connecting an AI
    list.replaceChildren(
      ...(notes.length
        ? notes.map((n) =>
            h(
              'button',
              { class: 'tile', type: 'button', onclick: () => show(n.id) },
              h('span', { class: 'name' }, n.title.trim() || 'Untitled'),
              h('span', { class: 'sub' }, `${n.versions} ${n.versions === 1 ? 'version' : 'versions'}, last edited ${when(n.updated_at)}`),
              h('span', { class: 'sub' }, oneLine(n.preview)),
            ),
          )
        : [h('p', { class: 'muted' }, 'No note has an earlier version yet.')]),
    );
  }

  (state.historyNote ? loadNote() : loadList()).catch((e) => {
    list.replaceChildren();
    setStatus(status, 'bad', `Couldn’t load the history: ${e}`);
  });

  return h('div', { class: 'page' }, title, lead, status, list, h('div', { class: 'actions' }, left, h('span', { class: 'spacer' }), backToNotes()));
}

// ---------------------------------------------------------------- import

const several = (n, word) => `${n} ${word}${n === 1 ? '' : 's'}`;

// File menu, Import Notes: an export of this app, or Markdown and text files. The core opens the
// system's dialog and reads what was chosen; nothing is added until the button under what it found.
function importView() {
  const status = h('div', { role: 'status' });
  const found = h('div');
  const footer = h('div', { class: 'actions' });
  const leaveLink = () => linkBtn('Back to my notes', () => call('close').catch((e) => toast(String(e))));
  const folder = btn('Choose a folder…', () => choose(false));
  const files = btn('Choose files…', () => choose(true));
  const working = (on) => (folder.disabled = files.disabled = on);
  const clear = () => {
    status.className = '';
    status.replaceChildren();
  };

  const leftOut = (s) =>
    s.skipped_total
      ? [
          h('h2', {}, `${s.skipped_total} left out`),
          ...s.skipped.map((x) => h('div', { class: 'muted small' }, `${x.name}: ${x.why}`)),
          s.skipped_total > s.skipped.length ? h('div', { class: 'muted small' }, `and ${s.skipped_total - s.skipped.length} more.`) : '',
        ]
      : [];

  function show(s) {
    const lines = [];
    if (s.added) lines.push(`${several(s.added, 'note')} to add.`);
    if (s.beside) lines.push(`${s.beside} of them ${s.beside === 1 ? 'differs from a note' : 'differ from notes'} you have now, and will be added beside ${s.beside === 1 ? 'it' : 'them'}.`);
    if (s.files) lines.push(`${several(s.files, 'attached file')} to add.`);
    if (s.already) lines.push(`${several(s.already, 'note')} ${s.already === 1 ? 'is' : 'are'} here already and will be left alone.`);
    const some = s.added || s.files;
    if (!some) lines.push(s.already || s.skipped_total ? 'There is nothing to add.' : 'No notes were found there.');
    const label = s.added ? `Import ${several(s.added, 'note')}` : `Add ${several(s.files, 'file')}`;
    found.replaceChildren(
      h('h2', {}, 'What was found'),
      h('p', { class: 'muted small' }, s.from),
      ...lines.map((text) => h('p', {}, text)),
      ...leftOut(s),
    );
    footer.replaceChildren(leaveLink(), h('span', { class: 'spacer' }), some ? btn(label, run, 'primary') : '');
  }

  async function choose(isFiles) {
    working(true);
    clear();
    found.replaceChildren();
    footer.replaceChildren(h('span', { class: 'spacer' }), leaveLink());
    try {
      const s = await call('import_pick', { files: isFiles });
      if (s) show(s);
    } catch (e) {
      setStatus(status, 'bad', String(e));
    }
    working(false);
  }

  async function run() {
    working(true);
    footer.replaceChildren();
    setStatus(status, 'busy', 'Importing…');
    try {
      const done = await call('import_run');
      const files = done.files ? ` and ${several(done.files, 'attached file')}` : '';
      found.replaceChildren(...leftOut(done));
      setStatus(status, 'ok', `Added ${several(done.added, 'note')}${files}.`);
      footer.replaceChildren(h('span', { class: 'spacer' }), backToNotes());
    } catch (e) {
      found.replaceChildren();
      setStatus(status, 'bad', `Not imported: ${e}`);
      footer.replaceChildren(h('span', { class: 'spacer' }), leaveLink());
    }
    working(false);
  }

  footer.append(h('span', { class: 'spacer' }), leaveLink());

  return h(
    'div',
    { class: 'page' },
    h('h1', {}, 'Import notes'),
    h('p', { class: 'lead' }, 'Bring notes into the app. The ones you have now are not changed or replaced.'),
    h(
      'div',
      { class: 'facts' },
      fact('An export from this app', 'Choose the folder that File, Export Notes made, the one with items.json in it. Notes come back with their dates, fields and attached files. The Trash and the note history are not part of an export.'),
      fact('Markdown or text files', 'Each .md or .txt file becomes a note, including those in folders inside the one you choose. Pictures and other files they link to are not brought in.'),
    ),
    h('div', { class: 'inline', style: 'margin-top:28px' }, folder, files),
    status,
    found,
    footer,
  );
}

// ---------------------------------------------------------------- restore a backup

const listed = (parts) => (parts.length > 1 ? `${parts.slice(0, -1).join(', ')} and ${parts.at(-1)}` : parts[0]);

/** What a copy holds, and what putting it back would change. */
function describeCopy(holds) {
  if (!holds) return 'This copy can’t be read.';
  const changes = [];
  if (holds.back) changes.push(`bring back ${several(holds.back, 'note')}`);
  if (holds.older) changes.push(`put ${several(holds.older, 'note')} back to how ${holds.older === 1 ? 'it was' : 'they were'}`);
  if (holds.gone) changes.push(`remove ${several(holds.gone, 'note')} that ${holds.gone === 1 ? 'is' : 'are'} not in it`);
  const count = several(holds.notes, 'note');
  return changes.length ? `${count}. Restoring it would ${listed(changes)}.` : `${count}, the same as you have now.`;
}

// File menu, Restore a Backup: the daily copies of the notes, and the ones made by restoring.
function backupsView() {
  const status = h('div', { role: 'status' });
  const list = h('div', {}, h('div', { class: 'skeleton' }), h('div', { class: 'skeleton' }));
  // A date without a time is read as local, so it is not shown as the day before.
  const taken = (c) => (c.taken_at ? when(c.taken_at) : new Date(`${c.date}T00:00`).toLocaleDateString(undefined, { dateStyle: 'medium' }));

  async function restore(c) {
    for (const button of list.querySelectorAll('button')) button.disabled = true;
    setStatus(status, 'busy', 'Restoring…');
    try {
      const { kept } = await call('backup_restore', { name: c.name });
      state.damaged = '';
      const undo = kept ? ' What you had just before is under “From before a restore”, if you want it back.' : '';
      setStatus(status, 'ok', `Restored the copy from ${taken(c)}.${undo}`);
      damaged.hidden = true;
    } catch (e) {
      setStatus(status, 'bad', `Not restored: ${e}`);
    }
    await load();
    status.scrollIntoView({ block: 'nearest' });
  }

  const row = (c) =>
    h(
      'div',
      { class: 'panel' },
      h(
        'div',
        { class: 'row' },
        h('div', { class: 'grow' }, h('div', { class: 'title' }, taken(c)), h('div', { class: 'muted small' }, describeCopy(c.holds))),
        c.holds ? twiceBtn('Restore', 'Click again to restore', () => restore(c), 'small') : null,
      ),
    );

  async function load() {
    try {
      const copies = await call('backups');
      const daily = copies.filter((c) => !c.before_restore);
      const before = copies.filter((c) => c.before_restore);
      list.replaceChildren(
        h('h2', {}, 'Daily backups'),
        ...(daily.length ? daily.map(row) : [h('p', { class: 'muted' }, 'There are none yet. The app makes one a day, once there are notes.')]),
        ...(before.length ? [h('h2', {}, 'From before a restore'), ...before.map(row)] : []),
      );
    } catch (e) {
      list.replaceChildren();
      setStatus(status, 'bad', `Couldn’t list the backups: ${e}`);
    }
  }
  load();

  const damaged = h('div', { class: 'note', role: 'alert' }, state.damaged ? `${state.damaged} Restore a backup below to get your notes back.` : '');
  damaged.hidden = !state.damaged;

  return h(
    'div',
    { class: 'page wide' },
    h('h1', {}, 'Restore a backup'),
    h('p', { class: 'lead' }, 'Take your notes back to how they were on an earlier day. The app keeps a copy for each day it was open, the newest seven.'),
    damaged,
    h(
      'div',
      { class: 'columns' },
      h(
        'div',
        { class: 'facts aside' },
        fact('Everything goes back, not one note', 'Your notes, the Trash and the note history become what the copy holds. For a single note, use File, Trash or File, Note History.'),
        fact('What you have now is kept first', 'So a restore can be undone from this screen. Your interface and settings are not touched.'),
      ),
      h('div', {}, status, list),
    ),
    h('div', { class: 'actions' }, h('span', { class: 'spacer' }), backToNotes()),
  );
}

// ---------------------------------------------------------------- start

async function init() {
  try {
    const ctx = await call('context');
    state.step = stepFrom(ctx.step);
    state.firstRun = !!ctx.first_run;
    state.problem = ctx.problem || '';
    state.historyNote = ctx.history_note || null;
    state.damaged = ctx.damaged || '';
    state.problemHeading = ctx.problem_heading || '';
    // Opened again from the menu: paint in the look the user already chose.
    state.appearance = ctx.appearance || 'system';
    applyAppearance(state.appearance);
    applyTheme(ctx.theme);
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
    state.firstRun = !!ctx.first_run;
    state.problem = ctx.problem || '';
    state.historyNote = ctx.history_note || null;
    state.damaged = ctx.damaged || '';
    state.problemHeading = ctx.problem_heading || '';
    applyAppearance(state.appearance);
    applyTheme(ctx.theme);
    applyName(ctx);
  }
  setStep(stepFrom(e.payload));
});

init();
