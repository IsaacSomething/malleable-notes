// AI panel (docked on the left of the main window): sends prompts to the embedded ACP
// agent and renders its streamed session updates, tool calls and permission requests.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
const input = $('input');
const log = $('log');
const sendBtn = $('send');
const composer = document.querySelector('.composer');
const { h, linkBtn, setStatus: setMessage } = window.AiConnect;

let busy = false;
let agentEl = null;
let thoughtEl = null;
const tools = new Map();

// While a request runs, the end of the conversation shows a small spinner and a line of text that
// changes every few seconds, so the panel never looks stuck. It starts when a prompt is sent and
// stops when the request ends (see stopWorking's callers). The words are plain filler, not a report of
// what the AI is doing; the one exception is the first moment, when the agent is being started and the
// core says which one.
const WORKING_WORDS = ['Thinking…', 'Working on it…', 'Pondering…', 'Putting it together…', 'Mulling it over…', 'Sorting it out…'];
const WORKING_EVERY_MS = 2600;
const working = el('div', 'working'); // `el` is a function declaration below, so it is available here
working.append(el('span', 'spinner'));
let workingTimer = null;
let workingIndex = 0;
let startMessage = ''; // the core's "Starting …" text while the agent is starting

const OWN_PREFIX = /^mcp__malleable-notes__/;
const prettyTool = (title) =>
  String(title || 'tool').replace(OWN_PREFIX, '').replace(/^mcp__([^_]+)__/, '$1: ');

// Plain words, not symbols.
const toolState = (status) => ({ completed: 'done', failed: 'failed' })[status] || 'working';

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

function append(node) {
  $('hint')?.remove();
  const nearBottom = log.scrollHeight - log.scrollTop - log.clientHeight < 60;
  // New content goes above the working indicator, which stays last.
  if (working.parentNode === log) log.insertBefore(node, working);
  else log.appendChild(node);
  if (nearBottom) log.scrollTop = log.scrollHeight;
  return node;
}

/** The newest thing in the conversation (not counting the working indicator). */
const lastContent = () => (working.parentNode === log ? working.previousElementSibling : log.lastElementChild);

function showWorkingText() {
  const text = agentState === 'starting' && startMessage ? startMessage : WORKING_WORDS[workingIndex % WORKING_WORDS.length];
  const current = working.querySelector('.working-word');
  if (current?.textContent === text) return;
  current?.remove();
  working.append(el('span', 'working-word', text)); // a new element, so its fade-in plays again
}

function startWorking() {
  if (workingTimer) return;
  workingIndex = 0;
  log.appendChild(working);
  log.setAttribute('aria-busy', 'true');
  showWorkingText();
  log.scrollTop = log.scrollHeight;
  workingTimer = setInterval(() => {
    workingIndex += 1;
    showWorkingText();
  }, WORKING_EVERY_MS);
}

function stopWorking() {
  clearInterval(workingTimer);
  workingTimer = null;
  working.remove();
  working.querySelector('.working-word')?.remove();
  log.removeAttribute('aria-busy');
}

function setBusy(value) {
  const changed = busy !== value;
  busy = value;
  sendBtn.disabled = value;
  $('stop-hint').hidden = !value;
  // The model and level can only change between requests: the open pane follows.
  if (changed && modalPane === 'model') showModelPane();
}

let agentState = 'idle';
// True from sending a message until its request ends. The agent also starts by itself when the
// panel opens (so the model and level can be offered before the first message): that start is not
// a request and must not keep the panel from sending.
let requestActive = false;

// ---- The modal
//
// One modal inside the panel holds either the AI settings or the model and level, never both. While
// it is open the conversation and the text box behind it are dimmed and cannot be reached.
const modal = $('modal');
let modalPane = null; // 'settings' | 'model' | null

function openModal(pane) {
  modalPane = pane;
  modal.hidden = false;
  $('settings').hidden = pane !== 'settings';
  $('model-pane').hidden = pane !== 'model';
  log.inert = composer.inert = true;
}

function closeModal() {
  modalPane = null;
  modal.hidden = true;
  $('settings').hidden = true;
  $('model-pane').hidden = true;
  log.inert = composer.inert = false;
}

// ---- Model and level
//
// The AI reports what it can do (for Claude: its models and effort levels). The panel offers a
// "Model & level" button, only when there is something to choose, and the button opens a modal with
// one drop-down per option, in the AI's own words. A pick goes back to the AI; the core remembers
// it for next time and re-sends the refreshed list, because a new model can change which levels
// exist. "Level" is what the thinking or effort option is called here, whatever the AI calls it.
const modelBtn = $('model-btn');
const modelPane = $('model-pane');
let optionViews = [];
let pickerTimer = null;
let paneNote = ''; // a problem to show in the modal (the conversation behind it is out of sight)
let lastPick = ''; // the drop-down just used, so the keyboard stays on it when the list refreshes

const optionLabel = (view) => (view.category === 'thought_level' ? 'Level' : view.name);
const choiceName = (view, value) => view.choices.find((c) => c.value === value)?.name ?? value;

function renderOptions(views) {
  clearTimeout(pickerTimer);
  optionViews = Array.isArray(views) ? views : [];
  modelBtn.hidden = optionViews.length === 0;
  modelBtn.title = optionViews.length
    ? `Now: ${optionViews.map((v) => `${optionLabel(v)} ${choiceName(v, v.current)}`).join(', ')}`
    : 'Choose the model and level';
  if (modalPane === 'model') {
    if (optionViews.length) showModelPane();
    else closeModelPane(); // the AI went away (a new session, a different AI): nothing left to choose
  }
}

function showModelPane() {
  const fields = optionViews.map((view) => {
    const id = `pick-${view.id}`;
    const hint = h('div', { class: 'hint' });
    const describe = (value) => {
      hint.textContent = view.choices.find((c) => c.value === value)?.description || '';
      hint.hidden = !hint.textContent;
    };
    const select = h(
      'select',
      { id, 'aria-label': optionLabel(view), value: view.current, disabled: busy },
      view.choices.map((c) => h('option', { value: c.value, title: c.description }, c.name)),
    );
    select.addEventListener('change', () => {
      describe(select.value);
      chooseOption(view, select);
    });
    describe(view.current);
    return h('div', { class: 'field' }, h('label', { for: id }, optionLabel(view)), select, hint);
  });
  const focused = (modelPane.contains(document.activeElement) ? document.activeElement.id : '') || lastPick;
  modelPane.replaceChildren(
    ...[
      h('div', { class: 'settings-head' }, h('h1', {}, 'Model and level'), linkBtn('Close', closeModelPane)),
      h('p', { class: 'lead' }, 'Applies from your next message, and is remembered for this AI.'),
      ...fields,
      busy && h('div', { class: 'busy-note' }, 'The AI is working. You can change these when it has finished.'),
      paneNote && h('div', { class: 'busy-note' }, paneNote),
    ].filter(Boolean), // replaceChildren would print a null as the word "null"
  );
  if (focused) document.getElementById(focused)?.focus(); // keep the keyboard where it was
}

function openModelPane() {
  if (!optionViews.length) return;
  paneNote = '';
  lastPick = '';
  openModal('model');
  showModelPane();
  modelPane.querySelector('select')?.focus();
}

function closeModelPane() {
  if (modalPane !== 'model') return;
  clearTimeout(pickerTimer);
  closeModal();
  input.focus();
}

async function chooseOption(view, select) {
  paneNote = '';
  lastPick = select.id;
  const value = select.value;
  modelPane.querySelectorAll('select').forEach((s) => (s.disabled = true));
  try {
    await invoke('acp_set_option', { id: view.id, value });
    // The refreshed list arrives as `acp:options`; if it never does, give the drop-downs back.
    pickerTimer = setTimeout(() => renderOptions(optionViews), 10000);
  } catch (e) {
    renderOptions(optionViews); // back to what is really in force
    paneNote = String(e);
    if (modalPane === 'model') showModelPane();
  }
}

const loadOptions = () => invoke('acp_options').then(renderOptions).catch(() => {});

function setStatus({ state, agent, message }) {
  agentState = state;
  startMessage = state === 'starting' ? message || '' : '';
  // A request that ends without a "done" event (the agent failed to start, or the session was
  // replaced) must not leave the indicator spinning. "ready" is not one of those: it also
  // occurs between starting and working.
  if (state === 'idle' || state === 'error' || state === 'unconfigured') {
    stopWorking();
    requestActive = false;
  } else if (workingTimer) showWorkingText();
  $('dot').className = `dot ${state}`;
  const labels = {
    unconfigured: 'not connected',
    idle: 'idle',
    starting: 'starting…',
    ready: 'ready',
    busy: 'working…',
    error: 'error',
  };
  $('status').textContent = state === 'unconfigured' ? 'No AI connected' : `${agent || 'Agent'} · ${labels[state] || state}`;
  setBusy(state === 'busy' || (state === 'starting' && requestActive));
  if (state === 'error' && message) append(el('div', 'msg error', message));
  if (state === 'unconfigured' && !log.querySelector('.setup-card')) append(setupCard());
  if (state !== 'unconfigured') log.querySelector('.setup-card')?.remove();
}

// Shown instead of a request when no AI is connected yet.
function setupCard() {
  const card = el('div', 'permission setup-card');
  card.append(
    el('div', 'title', 'Connect an AI to get started'),
    el('div', 'detail', 'The AI panel needs an AI to work. It takes about a minute and works with Ollama, OpenAI, Claude, Gemini, OpenRouter and more.'),
  );
  const b = el('button', '', 'Set up AI');
  b.onclick = openSettings;
  card.append(b);
  return card;
}

// ---- AI settings, inside the panel
//
// Connecting, switching and removing an AI happens right here, in the modal, using the same
// screens as the welcome flow (ai-connect.js). The operations run through the core's one gated
// command, which lets this page run only the connection ones.

let settingsOpen = false;
let aiChanged = false; // an AI was connected, switched or removed while the settings were open

const settings = window.AiConnect.create({
  call: (op, args) => invoke('setup_call', { op, args: args ?? {} }),
  rerender: () => showSettings(),
  heading: () => h('div', { class: 'settings-head' }, h('h1', {}, 'AI settings'), linkBtn('Close', closeSettings)),
  onChange: () => {
    aiChanged = true;
  },
  onConnected: () => {
    aiChanged = true;
    closeSettings();
  },
});

function showSettings() {
  if (!settingsOpen) return;
  $('settings-body').replaceChildren(settings.view());
  $('settings').scrollTop = 0;
}

async function openSettings() {
  closeModelPane(); // only one thing in the modal at a time
  settingsOpen = true;
  aiChanged = false;
  openModal('settings');
  settings.reset();
  showSettings(); // what we already know, while the list is fetched again
  try {
    await settings.load();
    showSettings();
  } catch (e) {
    const status = h('div');
    setMessage(status, 'bad', `Couldn’t load the AI settings: ${e}`);
    $('settings-body').replaceChildren(status, h('div', { class: 'settings-head' }, linkBtn('Close', closeSettings)));
  }
}

function closeSettings() {
  if (!settingsOpen) return;
  settingsOpen = false;
  $('settings-body').replaceChildren();
  closeModal();
  if (aiChanged) {
    aiChanged = false;
    // The core ended the old agent session when the AI changed; the log starts over to match.
    stopWorking();
    log.replaceChildren();
    tools.clear();
    agentEl = null;
    thoughtEl = null;
    const now = settings.active();
    const name = now ? (now.model ? `${now.label} · ${now.model}` : now.label) : '';
    append(el('div', 'msg notice', name ? `Now using ${name}. Started a new session.` : 'Started a new session.'));
  }
  // Show the AI that is in use now (or the setup card, if none is).
  invoke('acp_status').then(setStatus).catch(() => {});
  input.focus();
}

// Text queued by the app (for example "Tidy Up UI…"): show it for review.
async function takePrefill() {
  try {
    const text = await invoke('command_bar_take_prefill');
    if (text) {
      closeSettings(); // the request goes in the chat box, which the modal covers
      closeModelPane();
      input.value = text;
      autosize();
      input.focus();
      input.setSelectionRange(text.length, text.length);
    }
  } catch (_) {}
}

function textOf(content) {
  if (!content) return '';
  if (Array.isArray(content)) return content.map(textOf).join('');
  if (content.type === 'text') return content.text || '';
  if (content.content) return textOf(content.content);
  return '';
}

function render(u) {
  switch (u.sessionUpdate) {
    case 'agent_message_chunk': {
      thoughtEl = null;
      if (!agentEl) agentEl = append(el('div', 'msg agent', ''));
      agentEl.textContent += textOf(u.content);
      break;
    }
    case 'agent_thought_chunk': {
      if (!thoughtEl) thoughtEl = append(el('div', 'msg thought', ''));
      thoughtEl.textContent += textOf(u.content);
      break;
    }
    case 'tool_call': {
      agentEl = null;
      thoughtEl = null;
      const row = el('div', `tool ${u.status || 'pending'}`);
      row.append(el('span', 'name', prettyTool(u.title)), el('span', 'state', toolState(u.status)));
      tools.set(u.toolCallId, row);
      append(row);
      break;
    }
    case 'tool_call_update': {
      const row = tools.get(u.toolCallId);
      if (!row) break;
      if (u.title) row.querySelector('.name').textContent = prettyTool(u.title);
      if (u.status) {
        row.className = `tool ${u.status}`;
        row.querySelector('.state').textContent = toolState(u.status);
      }
      break;
    }
    case 'plan': {
      const plan = el('div', 'plan');
      for (const entry of u.entries || []) plan.append(el('div', entry.status, entry.content));
      const prev = lastContent();
      if (prev?.classList.contains('plan')) prev.replaceWith(plan);
      else append(plan);
      break;
    }
    default:
      break;
  }
}

function showPermission({ id, request }) {
  const call = request.toolCall || {};
  const card = el('div', 'permission');
  card.append(el('div', 'title', `Allow ${prettyTool(call.title)}?`));
  if (call.rawInput) {
    card.append(el('div', 'detail', JSON.stringify(call.rawInput, null, 1).slice(0, 1200)));
  }
  const answer = (optionId) => {
    card.classList.add('answered');
    invoke('acp_permission_respond', { id, optionId }).catch(() => {});
  };
  for (const option of request.options || []) {
    const b = el('button', option.kind.startsWith('reject') ? 'reject' : '', option.name);
    b.onclick = () => answer(option.optionId);
    card.append(b);
  }
  append(card);
}

async function send(text) {
  text = (text ?? input.value).trim();
  if (!text || busy) return;
  if (agentState === 'unconfigured') {
    if (!log.querySelector('.setup-card')) append(setupCard());
    return;
  }
  input.value = '';
  autosize();
  agentEl = null;
  thoughtEl = null;
  if (log.querySelector('.msg')) append(el('hr', 'divider'));
  append(el('div', 'msg user', text));
  requestActive = true;
  setBusy(true);
  startWorking();
  try {
    await invoke('acp_prompt', { text });
  } catch (err) {
    stopWorking();
    append(el('div', 'msg error', String(err)));
    requestActive = false;
    setBusy(false);
  }
}

function autosize() {
  input.style.height = 'auto';
  input.style.height = Math.min(input.scrollHeight, 200) + 'px';
}

input.addEventListener('input', autosize);
input.addEventListener('keydown', (e) => {
  if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
    e.preventDefault();
    send();
  }
});
sendBtn.addEventListener('click', () => send());
$('ai-settings').addEventListener('click', openSettings);
modelBtn.addEventListener('click', openModelPane);
// A click on the dimmed area closes the small modal. The AI settings only close with their own
// Close link or Esc, so a half-filled form isn't lost to a stray click.
modal.addEventListener('mousedown', (e) => {
  if (e.target === modal && modalPane === 'model') closeModelPane();
});
$('new-session').addEventListener('click', async () => {
  await invoke('acp_new_session');
  stopWorking();
  log.replaceChildren();
  tools.clear();
  append(el('div', 'msg notice', 'Started a new session.'));
});
document.querySelectorAll('[data-example]').forEach((li) =>
  li.addEventListener('click', () => send(li.textContent)),
);

$('close').addEventListener('click', () => invoke('command_bar_hide').catch(() => {}));

// On Windows the panel covers the left end of the title bar, so its header drags the window
// (and double-click maximises it) like the bar does.
if (/Windows/.test(navigator.userAgent)) {
  // The first press on a panel that does not have focus also moves focus here, and that
  // native focus change cancels a window drag started in the same instant (verified: the
  // drag only worked once the panel was focused). So after a focus change, wait for it to settle.
  let focusedAt = 0;
  window.addEventListener('focus', () => (focusedAt = performance.now()), true);
  document.querySelector('.head').addEventListener('mousedown', (e) => {
    if (e.button !== 0 || e.target.closest('button')) return;
    const action = e.detail === 2 ? 'toggle_maximize' : 'drag';
    const go = () => invoke('window_control', { action }).catch(() => {});
    const since = performance.now() - focusedAt;
    if (since < 150) setTimeout(go, 180 - since);
    else go();
  });
}

// Esc closes the modal when one is open; otherwise it stops a running request. It does not close
// the panel, which stays open like a side bar. Ctrl+K (or the Close link) closes that.
window.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') {
    if (modalPane) {
      e.preventDefault();
      if (modalPane === 'settings') closeSettings();
      else closeModelPane();
    } else if (busy) {
      e.preventDefault();
      invoke('acp_cancel');
    }
  } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
    e.preventDefault();
    invoke('command_bar_hide');
  }
});

// Drag the right edge to resize. The core clamps the width to what the window allows,
// resizes this view and moves the notes UI over, so all this does is report the pointer.
(() => {
  const grip = $('grip');
  let dragging = false;
  let pending = null;
  let inFlight = false;
  const push = async () => {
    if (inFlight || pending === null) return;
    const width = pending;
    pending = null;
    inFlight = true;
    try {
      await invoke('command_bar_resize', { width });
    } catch (_) {}
    inFlight = false;
    push();
  };
  grip.addEventListener('pointerdown', (e) => {
    dragging = true;
    grip.setPointerCapture(e.pointerId);
    grip.classList.add('dragging');
    e.preventDefault();
  });
  grip.addEventListener('pointermove', (e) => {
    if (!dragging) return;
    pending = Math.round(e.clientX + 3);
    push();
  });
  const stop = () => {
    dragging = false;
    grip.classList.remove('dragging');
  };
  grip.addEventListener('pointerup', stop);
  grip.addEventListener('pointercancel', stop);
})();

listen('acp:update', (e) => render(e.payload));
listen('acp:status', (e) => setStatus(e.payload));
listen('acp:permission', (e) => showPermission(e.payload));
listen('acp:notice', (e) => {
  // With the model and level modal open the conversation is out of sight, so a problem with a
  // change (for example "wait for the agent to finish") is shown there.
  if (modalPane === 'model') {
    paneNote = String(e.payload);
    showModelPane();
  } else append(el('div', 'msg notice', String(e.payload)));
});
listen('acp:done', (e) => {
  stopWorking();
  agentEl = null;
  thoughtEl = null;
  const p = e.payload || {};
  if (p.error) append(el('div', 'msg error', p.error));
  else if (p.stopReason === 'cancelled') append(el('div', 'msg notice', 'Stopped.'));
  requestActive = false;
  setBusy(false);
});
listen('acp:options', (e) => renderOptions(e.payload));
listen('command-bar:shown', () => {
  input.focus();
  takePrefill();
  // The AI may have been connected on the setup screen since last time.
  invoke('acp_status').then(setStatus).catch(() => {});
  loadOptions(); // the panel may have missed the event while it was closed
});

invoke('acp_status').then(setStatus).catch(() => {});
loadOptions();
takePrefill();
input.focus();
