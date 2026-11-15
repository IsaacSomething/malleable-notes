// Welcome / "connect your AI" window. Everything here is plain DOM code that
// talks to the Rust core through a handful of commands. Text that comes from
// outside (model names, error messages) is only ever inserted as text.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

// Every privileged operation goes through one command that the core only honours
// while this page is showing (see onboarding.rs).
const call = (op, args) => invoke('setup_call', { op, args: args ?? {} });

const view = document.getElementById('view');
const STEPS = ['welcome', 'appearance', 'ai', 'try'];
const EXAMPLES = [
  'Add a Kanban board for my tasks',
  'Put a Pomodoro timer in the header',
  'Switch to a warm sepia theme with a serif font',
];

const state = {
  step: 'welcome',
  appearance: 'system', // the saved base look: system | light | dark | reading
  version: '', // the app's version, for the About screen
};

// ---------------------------------------------------------------- helpers

// Small DOM helpers, and the "connect an AI" screens, are shared with the AI panel's
// settings view (ai-connect.js).
const { h, btn, linkBtn, toast, setStatus } = window.AiConnect;

// Step 3, connecting an AI. A saved AI moves on to the last step.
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
// separate "Start over" and "About" screens.
const stepFrom = (name) => (['ai', 'reset', 'about'].includes(name) ? name : 'welcome');

function render() {
  const n = STEPS.indexOf(state.step) + 1; // 0 for the "Start over" and "About" screens
  document.getElementById('step-label').textContent = n ? `Step ${n} of ${STEPS.length}` : '';
  document.getElementById('progress').style.width = `${(n / STEPS.length) * 100}%`;
  onSystemChange = null;
  const page = { welcome: welcomeView, appearance: appearanceView, ai: aiView, try: tryView, reset: resetView, about: aboutView }[state.step]();
  view.replaceChildren(page);
  view.scrollTop = 0;
}

function finish(openBar, prefill) {
  return call('finish', { open_bar: openBar, prefill: prefill || null }).catch((e) => toast(String(e)));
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
      'Malleable Notes is a note app whose look and features are rewritten, while you watch, by an AI that you connect. Want a Kanban board, a timer or a calmer design? Just ask for it.',
    ),
    h(
      'div',
      { class: 'facts' },
      fact('Your notes stay on your computer', 'They live in a database on this machine. There is no account and nothing is uploaded.'),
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
      btn('Continue', () => setStep('appearance'), 'primary'),
    ),
  );
}

// ---------------------------------------------------------------- 2. appearance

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
      linkBtn('Back', () => setStep('welcome')),
      h('span', { class: 'spacer' }),
      btn('Continue', () => setStep('ai'), 'primary'),
    ),
  );
}

// ---------------------------------------------------------------- 3. connect an AI

// The screens themselves live in ai-connect.js; `connectAi` is set up near the top.
const aiView = () => connectAi.view();

// ---------------------------------------------------------------- 4. try it

function tryView() {
  const a = active();
  const page = h('div', { class: 'page' });
  const aName = a ? (a.model ? `${a.label} · ${a.model}` : a.label) : '';
  page.append(
    a
      ? h('div', { class: 'connected' }, h('div', {}, h('div', { class: 'title' }, `Connected to ${aName}`), h('div', { class: 'muted' }, 'You’re ready to reshape your notes app.')))
      : h('div', { class: 'connected none' }, h('div', {}, h('div', { class: 'title' }, 'No AI connected yet'), h('div', { class: 'muted' }, 'The notes app works fine without one, but you need an AI to change it.'), linkBtn('Connect one now', () => setStep('ai')))),
    h('h1', { style: 'margin-top:36px' }, 'How to change your app'),
    h(
      'ol',
      { class: 'how' },
      h('li', {}, 'Press ', h('kbd', {}, 'Ctrl'), ' ', h('kbd', {}, 'K'), ' anywhere in the app (or use the AI menu).'),
      h('li', {}, 'Describe what you want in plain words.'),
      h('li', {}, 'Watch the app rebuild itself. Undo with ', h('kbd', {}, 'Ctrl'), ' ', h('kbd', {}, 'Shift'), ' ', h('kbd', {}, 'Z'), ' or choose Restore Version in the UI menu.'),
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

// ---------------------------------------------------------------- about

function aboutView() {
  return h(
    'div',
    { class: 'page' },
    h('h1', {}, 'Malleable Notes'),
    h('p', { class: 'lead' }, 'A local-first note app whose look and features are rewritten, while you watch, by an AI that you connect.'),
    h(
      'div',
      { class: 'facts' },
      fact('Version', state.version || 'unknown'),
      fact('Your notes stay on this computer', 'They live in a database on this machine, and File, Open Data Folder shows where. There is no account and nothing is uploaded.'),
      fact('Every change can be undone', 'Each change to the interface is saved as a version. UI, Restore Version brings any of them back, and Ctrl+Shift+Z undoes the last one.'),
      fact('Built with', 'Rust and Tauri for the app, and Alpine.js in the default interface.'),
    ),
    h('div', { class: 'actions' }, h('span', { class: 'spacer' }), btn('Back to my notes', () => call('close').catch((e) => toast(String(e))), 'primary')),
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
  // The look may have changed under us (Start over resets it).
  const ctx = await call('context').catch(() => null);
  if (ctx) {
    state.appearance = ctx.appearance || 'system';
    state.version = ctx.version || state.version;
    applyAppearance(state.appearance);
  }
  setStep(stepFrom(e.payload));
});

init();
