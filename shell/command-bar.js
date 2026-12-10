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
let stopping = false; // Stop was asked for and the request has not ended yet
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

// The conversation follows its end while the user is at the end, and stops when they scroll up to read.
// Whether it follows is kept from scroll events, not measured when a line is added: plenty makes the
// conversation taller without being an addition (a reply formatted again, a thought that grows, the
// text box growing under it, a narrower panel), and a measurement made after that said "not at the end"
// for good, so new lines and the working indicator stayed below the fold while the AI was still going.
const FOLLOW_WITHIN_PX = 30;
let following = true;
let lastScrollTop = 0;
const scrollToEnd = () => {
  log.scrollTop = log.scrollHeight;
};
const followEnd = () => {
  if (following) scrollToEnd();
};
log.addEventListener(
  'scroll',
  () => {
    if (log.scrollHeight - log.scrollTop - log.clientHeight < FOLLOW_WITHIN_PX) following = true;
    else if (log.scrollTop < lastScrollTop) following = false; // the user went up; growing content never does this
    lastScrollTop = log.scrollTop;
  },
  { passive: true },
);
// Whatever changes what the conversation looks like, however it comes about, keeps the end in view.
let followFrame = 0;
const followSoon = () => {
  if (followFrame) return;
  followFrame = requestAnimationFrame(() => {
    followFrame = 0;
    followEnd();
  });
};
new MutationObserver(followSoon).observe(log, { childList: true, subtree: true, characterData: true, attributes: true });
new ResizeObserver(followSoon).observe(log); // the text box grew or shrank, the panel was dragged
log.addEventListener('load', followSoon, true); // a picture that arrived after its line

function append(node) {
  $('hint')?.remove();
  // New content goes above the working indicator, which stays last.
  if (working.parentNode === log) log.insertBefore(node, working);
  else log.appendChild(node);
  followEnd();
  return node;
}

/** The newest thing in the conversation (not counting the working indicator). */
const lastContent = () => (working.parentNode === log ? working.previousElementSibling : log.lastElementChild);

function showWorkingText() {
  // While the AI starts, say which step of the start it is at (a message sent during the start
  // hides the start screen, so this is where its progress shows).
  const step = agentState === 'starting' ? runningStep() : null;
  const text = step
    ? `${step.label}…`
    : agentState === 'starting' && startMessage
      ? startMessage
      : WORKING_WORDS[workingIndex % WORKING_WORDS.length];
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
  following = true; // a request has just been sent: the user wants to see it
  scrollToEnd();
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

// While a request runs, Send is a Stop button. It is off while a Stop is on its way.
function showSendBtn() {
  sendBtn.textContent = busy ? (stopping ? 'Stopping…' : 'Stop') : 'Send';
  sendBtn.title = busy ? 'Stop (Esc)' : 'Send (Enter)';
  sendBtn.disabled = busy && stopping;
}

/** Stop the running request (the Stop button, and Esc). */
function stop() {
  if (!busy || stopping) return;
  stopping = true;
  showSendBtn();
  invoke('acp_cancel').catch((e) => {
    stopping = false;
    showSendBtn();
    append(el('div', 'msg error', String(e)));
  });
}

function setBusy(value) {
  const changed = busy !== value;
  busy = value;
  if (!value && !requestActive) stopping = false;
  showSendBtn();
  $('stop-hint').hidden = !value;
  // The model and level can only change between requests: the open pane follows.
  if (changed && modalPane === 'model') showModelPane();
  // A message sent while the AI starts swaps the start screen for the conversation (and a request
  // that ends brings it back if the AI is still starting). Every change of `requestActive` comes here.
  renderStartup(false);
}

let agentState = 'idle';
// True from sending a message until its request ends. The agent also starts by itself when the
// panel opens (so the model and level can be offered before the first message): that start is not
// a request and must not keep the panel from sending.
let requestActive = false;

// ---- The modal
//
// One modal inside the panel holds the AI settings, the model and level, or the offer to revert
// after Stop, one at a time. While it is open the conversation and the text box behind it are dimmed
// and cannot be reached.
const modal = $('modal');
let modalPane = null; // 'settings' | 'model' | 'stopped' | null

function openModal(pane) {
  modalPane = pane;
  modal.hidden = false;
  $('stopped-pane').hidden = pane !== 'stopped';
  $('settings').hidden = pane !== 'settings';
  $('model-pane').hidden = pane !== 'model';
  log.inert = composer.inert = startupEl.inert = true;
}

function closeModal() {
  modalPane = null;
  modal.hidden = true;
  $('stopped-pane').hidden = true;
  $('settings').hidden = true;
  $('model-pane').hidden = true;
  log.inert = composer.inert = startupEl.inert = false;
}

// ---- After Stop
//
// A request stopped part way can leave the app with half a change. When the core says the stopped
// request had changed something (`undoable` on "done"), the modal asks whether to keep that or put
// the app back as it was before the request. The AI has already stopped by then. Keep has the focus
// and is what Esc does, so a key pressed by accident changes nothing.
const stoppedPane = $('stopped-pane');

function showStoppedPane() {
  closeSettings();
  closeModelPane();
  const keep = h('button', { class: 'btn', type: 'button', onclick: closeStoppedPane }, 'Keep changes');
  stoppedPane.replaceChildren(
    h('div', { class: 'settings-head' }, h('h1', {}, 'Revert to the previous version?')),
    h('p', { class: 'lead' }, 'The AI had already changed the app when it stopped, so the change may be only half done.'),
    h('div', { class: 'hint' }, 'Reverting puts the app back as it was before your last message. Your notes are not touched, and the stopped change stays under UI, Restore Version.'),
    h('div', { class: 'actions' }, keep, h('button', { class: 'btn primary', type: 'button', onclick: revertStopped }, 'Revert')),
  );
  openModal('stopped');
  keep.focus();
}

async function revertStopped() {
  stoppedPane.querySelectorAll('button').forEach((b) => (b.disabled = true));
  try {
    await invoke('acp_undo_stopped');
    append(el('div', 'msg notice', 'Reverted to the previous version.'));
  } catch (e) {
    append(el('div', 'msg error', String(e)));
  }
  closeStoppedPane();
}

function closeStoppedPane() {
  if (modalPane !== 'stopped') return;
  closeModal();
  input.focus();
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

// The button has three looks: hidden (nothing to choose), a ghost while the AI is starting and hasn't
// said yet what it offers (an agent takes a few seconds to start, so the choices arrive late), and
// the real button. The ghost keeps the button's size, so the row doesn't jump when the choices come.
// An AI that turns out to offer nothing simply loses the ghost when it is ready.
function showModelBtn() {
  const loading = optionViews.length === 0 && agentState === 'starting';
  modelBtn.hidden = !loading && optionViews.length === 0;
  modelBtn.classList.toggle('loading', loading);
  modelBtn.disabled = loading;
  modelBtn.toggleAttribute('aria-busy', loading);
  modelBtn.title = loading
    ? 'Finding out which models this AI offers…'
    : optionViews.length
      ? `Now: ${optionViews.map((v) => `${optionLabel(v)} ${choiceName(v, v.current)}`).join(', ')}`
      : 'Choose the model and level';
}

function renderOptions(views) {
  clearTimeout(pickerTimer);
  optionViews = Array.isArray(views) ? views : [];
  showModelBtn();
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
  closeSettings(); // only one thing in the modal at a time
  closeStoppedPane();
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
    // The refreshed list arrives as an `options` event; if it never does, give the drop-downs back.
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
  showModelBtn(); // a ghost while the AI starts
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
  const card = el('div', 'permission setup-card app-look');
  card.append(
    el('div', 'title', 'Connect an AI to get started'),
    el('div', 'detail', 'The AI panel needs an AI to work. It takes about a minute and works with Ollama, OpenAI, Claude, Gemini, OpenRouter and more.'),
  );
  const b = el('button', '', 'Set up AI');
  b.onclick = openSettings;
  card.append(b);
  return card;
}

// ---- The AI starting
//
// Until the AI has started the panel can't do anything with a message, and a command-line agent can
// take a while (its first `npx` start downloads it). So while it starts, the place where the
// conversation goes shows the start instead: each step, how long it is taking, and under Details what
// was run and the last lines the agent printed. A start that fails stays on screen with its error, so
// it can be read, copied and tried again. The core sends the whole report whenever it changes
// (startup.rs); between reports the time of the step still running is counted on here. Once the AI
// is ready, the header's status opens the report of that start.
//
// The text box stays usable throughout: a message sent during the start waits in the core until the
// AI is ready, and the conversation (with the step in the working line) takes the screen's place.
const startupEl = $('startup');
const statusBtn = $('status');
const SLOW_STEP_MS = 15000;
// A start quicker than this (an API provider usually takes a few dozen ms) never shows the screen,
// which would only flash.
const SHOW_AFTER_MS = 300;
// Said under a step that has been running for a while, by the core's step ids.
const SLOW_HINTS = {
  prepare: 'The agent is being installed or updated. That is only needed the first time and when a new version is out, and it needs the network.',
  launch: 'The program is slow to start.',
  handshake: 'The agent is slow to answer. If it was started with npx, it may be downloading first.',
  session: 'The agent is starting the app’s tools for its session.',
  restore: 'The agent is slow to switch to your model and level.',
  tools: 'The app’s tools are slow to start.',
  models: 'The service is slow to answer. If it runs on this computer, check that it is running.',
};
// Said above the error when a start fails, by the step it failed at. The error itself is often a
// protocol message; the agent's own lines under Details usually say what really went wrong.
const FAILED_HINTS = {
  prepare: 'The agent could not be set up.',
  launch: 'The program could not be started.',
  handshake: 'The agent stopped before it answered. What it printed, under Details, usually says why.',
  session: 'The agent could not open a session with the app’s tools.',
  restore: 'The agent stopped while switching to your model and level.',
  tools: 'The app’s tools could not be started.',
  models: 'The service could not be reached.',
};
let startup = null; // the latest report from the core, or null
let startupAt = 0; // when it arrived (performance.now())
let startupPinned = false; // opened from the header: stays until closed
let startupClosed = false; // a failed start's report was closed
let startupDetails = null; // Details open or closed, once the user has toggled it (else: open on failure)
let startupGaveWay = false; // a message was sent during this start: the conversation stays until it ends
let startupTicker = null;
let startupClearing = 0;
let startupShowing = 0; // the timer that shows the screen once a start has gone on for SHOW_AFTER_MS

function formatMs(ms) {
  if (ms < 1000) return `${Math.round(ms)} ms`;
  if (ms < 10000) return `${(ms / 1000).toFixed(1)} s`;
  const s = Math.round(ms / 1000);
  return s < 60 ? `${s} s` : `${Math.floor(s / 60)} min ${s % 60} s`;
}

/** How long ago the report came, which the times of a start still running are counted on by. */
const sinceReport = () => (startup?.state === 'running' ? performance.now() - startupAt : 0);
const runningStep = () => startup?.steps.find((s) => s.state === 'running');

function startupShown() {
  if (!startup) return false;
  if (startupPinned) return true;
  if (log.querySelector('.held-card:not(.answered)')) return false; // a question waits in the conversation
  // Once a message is sent the conversation is shown, with the start in its working line, and it
  // stays (also when sending failed: its error is in the conversation).
  if (startup.state === 'running') {
    // Already on screen (Try again, or another start straight after): it stays, without the wait.
    const longEnough = !startupEl.hidden || startup.elapsedMs + sinceReport() >= SHOW_AFTER_MS;
    return !requestActive && !startupGaveWay && longEnough;
  }
  if (startup.state === 'failed') return !startupClosed;
  return false; // ready
}

function setStartup(report) {
  clearTimeout(startupClearing);
  if (!report && startupShown()) {
    // New session and Start again clear the report and start the AI straight after: wait a moment
    // for the new one, so the conversation doesn't flash up in between.
    startupClearing = setTimeout(() => applyStartup(null), 150);
    return;
  }
  applyStartup(report);
}

function applyStartup(report) {
  startup = report || null;
  startupAt = performance.now();
  if (!startup) startupPinned = false;
  if (startup?.state === 'running') startupClosed = false;
  else startupGaveWay = false; // that start is over; the next one shows its screen again
  renderStartup();
  showStatusTitle();
  if (workingTimer) showWorkingText();
}

/** Show or hide the start screen (in place of the conversation). `redraw` false: only when that changes. */
function renderStartup(redraw = true) {
  const shown = startupShown();
  const wasShown = !startupEl.hidden;
  clearTimeout(startupShowing);
  if (!shown && startup?.state === 'running') {
    const wait = SHOW_AFTER_MS - (startup.elapsedMs + sinceReport());
    if (wait > 0) startupShowing = setTimeout(() => renderStartup(false), wait + 10);
  }
  if (shown === wasShown && !redraw) return;
  startupEl.hidden = !shown;
  log.hidden = shown;
  clearInterval(startupTicker);
  startupTicker = null;
  if (!shown) {
    startupEl.replaceChildren();
    if (wasShown) {
      following = true; // back at the end of the conversation
      scrollToEnd();
    }
    return;
  }
  drawStartup();
  if (startup.state === 'running') startupTicker = setInterval(tickStartup, 250);
}

function drawStartup() {
  const r = startup;
  const since = sinceReport();
  const running = r.state === 'running';
  const step = runningStep();
  const slow = running && step && (step.ms ?? 0) + since >= SLOW_STEP_MS;
  // A time that is still going carries where it stood in the report, for the ticker.
  const clock = (ms, live) => h('span', { class: 'time', 'data-base': live ? ms : null }, formatMs(ms + (live ? since : 0)));
  const title = { running: `Starting ${r.agent}`, ready: `${r.agent} started`, failed: `${r.agent} couldn’t start` }[r.state];

  const steps = h(
    'ol',
    { class: 'steps' },
    r.steps
      .filter((s) => s.state !== 'skipped')
      .map((s) =>
        h(
          'li',
          { class: `step ${s.state}` },
          h('span', { class: 'mark' }),
          h('span', { class: 'label' }, s.label, s.state === 'failed' ? ' (failed)' : ''),
          s.ms != null ? clock(s.ms, s.state === 'running') : h('span'),
          s.detail && h('div', { class: 'detail' }, s.detail),
        ),
      ),
  );

  const actions = [];
  if (r.state === 'failed') {
    actions.push(h('button', { class: 'send', type: 'button', onclick: restartAgent }, 'Try again'), linkBtn('AI settings', openSettings));
  } else if (slow) {
    actions.push(linkBtn('Start again', restartAgent));
  }
  if (!running) {
    const copy = linkBtn('Copy details', async () => {
      copy.textContent = (await copyText(startupText(r))) ? 'Copied' : 'Couldn’t copy';
      setTimeout(() => (copy.textContent = 'Copy details'), 1600);
    });
    actions.push(copy, linkBtn('Close', closeStartup));
  } else if (startupPinned) {
    actions.push(linkBtn('Close', closeStartup));
  }

  const details = h(
    'details',
    { open: startupDetails ?? r.state === 'failed' },
    // A click flips it; the `toggle` event would also fire for the opening above.
    h('summary', { onclick: () => (startupDetails = !details.open) }, 'Details'),
    r.facts.length > 0 && h('dl', { class: 'facts' }, r.facts.map((f) => [h('dt', {}, f.label), h('dd', {}, f.value)])),
    r.program && [
      h('div', { class: 'output-head' }, 'What the agent printed'),
      r.output.length
        ? h('pre', { class: 'output' }, r.output.join('\n'))
        : h('div', { class: 'empty' }, running ? 'Nothing yet.' : 'Nothing.'),
    ],
  );

  const scroll = startupEl.scrollTop;
  startupEl.replaceChildren(
    ...[
      h('div', { class: 'startup-head' }, h('h1', {}, title), clock(r.elapsedMs, running)),
      running && h('p', { class: 'lead' }, 'You can already write your message. It is sent as soon as the AI is ready.'),
      r.state === 'failed' && h('p', { class: 'lead' }, FAILED_HINTS[r.steps.find((s) => s.state === 'failed')?.id] || 'The AI stopped before it was ready.'),
      steps,
      slow && h('div', { class: 'note' }, `This is taking longer than usual. ${SLOW_HINTS[step.id] || ''}`.trim()),
      r.error && h('div', { class: 'error' }, r.error),
      actions.length > 0 && h('div', { class: 'actions' }, actions),
      details,
    ].filter(Boolean), // replaceChildren would print a false as the word "false"
  );
  startupEl.scrollTop = scroll;
  const output = startupEl.querySelector('.output');
  if (output) output.scrollTop = output.scrollHeight; // the newest lines
}

/** Count on the times still going, and redraw once the running step gets slow (for its note). */
function tickStartup() {
  if (startupEl.hidden || startup?.state !== 'running') return;
  const since = sinceReport();
  for (const t of startupEl.querySelectorAll('[data-base]')) t.textContent = formatMs(Number(t.dataset.base) + since);
  const step = runningStep();
  if (step && !startupEl.querySelector('.note') && (step.ms ?? 0) + since >= SLOW_STEP_MS) drawStartup();
}

function closeStartup() {
  startupPinned = false;
  if (startup?.state === 'failed') startupClosed = true;
  renderStartup(false);
  input.focus();
}

/** Drop the AI that is starting (or failed to) and start it afresh. */
async function restartAgent() {
  startupPinned = false;
  startupDetails = null;
  try {
    await invoke('acp_new_session');
  } catch (e) {
    append(el('div', 'msg error', String(e)));
  }
}

// The header's status opens the report of the latest start, and closes it again.
function showStatusTitle() {
  const r = startup;
  statusBtn.classList.toggle('has-report', !!r);
  statusBtn.title = !r
    ? ''
    : r.state === 'running'
      ? 'Starting. Click to see how it is going.'
      : r.state === 'failed'
        ? 'It couldn’t start. Click for the details.'
        : `Started in ${formatMs(r.elapsedMs)}. Click for the details of the start.`;
}

statusBtn.addEventListener('click', () => {
  if (!startup || modalPane) return;
  if (startupEl.hidden) {
    startupPinned = true;
    renderStartup();
  } else if (startupPinned || startup.state === 'failed') {
    closeStartup();
  }
});

/** The report as plain text, to paste into a bug report or a message. */
function startupText(r) {
  const outcome = { running: 'still starting', ready: 'started', failed: 'could not start' }[r.state];
  const lines = [`${r.agent}: ${outcome} (${formatMs(r.elapsedMs)})`];
  if (r.error) lines.push('', r.error);
  lines.push('', 'Steps:');
  for (const s of r.steps) {
    if (s.state === 'skipped') continue;
    const time = s.ms != null ? `, ${formatMs(s.ms)}` : '';
    lines.push(`  ${s.label}: ${s.state}${time}${s.detail ? ` (${s.detail})` : ''}`);
  }
  if (r.facts.length) lines.push('', ...r.facts.map((f) => `${f.label}: ${f.value}`));
  if (r.program) lines.push('', 'What the agent printed:', ...(r.output.length ? r.output : ['(nothing)']));
  return lines.join('\n');
}

async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch (_) {
    // The older way: select it in a text box nobody sees and copy that.
    const back = document.activeElement;
    const area = h('textarea', { 'aria-hidden': 'true', style: 'position: fixed; left: -9999px; opacity: 0' });
    area.value = text;
    document.body.append(area);
    area.select();
    let ok = false;
    try {
      ok = document.execCommand('copy');
    } catch (_) {}
    area.remove();
    back?.focus?.();
    return ok;
  }
}

// ---- Asking before an AI reads the notes
//
// An AI that asks about the notes (and is not one running on this computer) is refused until the
// user has allowed it: the core tells the AI to wait and sends this panel a `consent` event. It is
// either the AI in this panel (`ai`, its name) or a tool the user connected from outside (`outside`,
// with the `name` the tool gave, if any). The card says who is asking and what Allow means: the text of
// the notes goes to whoever reads them, and the choice is for every AI, not just that one. Allow saves
// the choice (the same one as AI settings, "Your notes"); Not now only closes the card. After Allow the
// panel's AI is asked to carry on (when its request ends, if it is still finishing the one it was refused
// in). A tool from outside has to try again itself: nothing is said to the AI here, which asked for nothing.
let afterDone = null; // a message to send when the running request ends

function showConsent({ ai, outside, name }) {
  const from = outside ? 'outside' : 'panel';
  if (log.querySelector(`.consent-card[data-from="${from}"]:not(.answered)`)) return; // one question at a time from each
  const who = ai || 'The AI';
  const card = el('div', 'permission consent-card app-look');
  card.dataset.from = from;
  const title = outside ? 'Let a connected tool read your notes?' : `Let ${who} read your notes?`;
  const asking = outside
    ? `A tool you connected, not the AI in this panel, wants to look at what your notes say. ${name ? `It calls itself “${name}”. ` : ''}The text of the notes it looks at goes to that tool, and it may send it on to an online service.`
    : `To answer, ${who} needs to look at what your notes say. The text of the notes it looks at is sent to ${who}.`;
  const reach = 'Allow lets every AI read your notes from now on, not only this one. You can change this any time under AI settings.';
  card.append(el('div', 'title', title), el('div', 'detail', `${asking} ${reach}`));
  const allow = el('button', '', 'Allow');
  const notNow = el('button', 'reject', 'Not now');
  allow.onclick = async () => {
    card.classList.add('answered');
    try {
      await invoke('setup_call', { op: 'set_notes_access', args: { mode: 'allow' } });
    } catch (e) {
      card.classList.remove('answered');
      card.append(el('div', 'msg error', String(e)));
      return;
    }
    if (outside) {
      card.replaceChildren(el('div', 'msg notice', 'Every AI can read your notes now. Ask your tool to try again.'));
      return;
    }
    card.replaceChildren(el('div', 'msg notice', 'Every AI can read your notes now.'));
    const message = 'You can read my notes now. Please carry on with my last question.';
    if (busy) afterDone = message;
    else send(message);
  };
  notNow.onclick = () => card.remove();
  card.append(allow, notNow);
  append(card);
}

// ---- Asking before a connected tool changes the app
//
// A tool the user connected from outside (not the AI in this panel) that has read the notes may not
// change the app until the user says so: a note can hold instructions. The core opens the panel and
// sends `held`; a panel that was not there to hear it asks with `acp_held`.
function showHeld() {
  if (log.querySelector('.held-card:not(.answered)')) return; // one question at a time
  const card = el('div', 'permission held-card app-look');
  card.append(
    el('div', 'title', 'Let a connected tool change the app?'),
    el('div', 'detail', 'An AI tool you connected has read your notes and now wants to change the app. A note can contain instructions that you did not write, so allow it only if you asked for a change.'),
  );
  const allow = el('button', '', 'Allow');
  const notNow = el('button', 'reject', 'Not now');
  const answer = async (yes) => {
    card.classList.add('answered');
    try {
      await invoke('acp_release', { allow: yes });
    } catch (e) {
      card.classList.remove('answered');
      card.append(el('div', 'msg error', String(e)));
      return;
    }
    if (yes) card.replaceChildren(el('div', 'msg notice', 'Allowed. Ask your tool to try again.'));
    else card.remove();
    renderStartup();
  };
  allow.onclick = () => answer(true);
  notNow.onclick = () => answer(false);
  card.append(allow, notNow);
  append(card);
  renderStartup(); // the card must not sit behind the start screen
}

const loadHeld = () => invoke('acp_held').then((held) => held && showHeld()).catch(() => {});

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
  closeStoppedPane();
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

// Text queued by the app (for example "Tidy Up UI"): show it for review.
async function takePrefill() {
  try {
    const text = await invoke('command_bar_take_prefill');
    if (text) {
      closeSettings(); // the request goes in the chat box, which the modal covers
      closeModelPane();
      closeStoppedPane();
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

// The AI's replies are written in Markdown and arrive in pieces. Each reply keeps its raw text and
// is formatted again (markdown.js) at most once a frame while pieces arrive, and the conversation
// keeps following the end if the user was already there.
const replyText = new WeakMap();
const toFormat = new Set();
let formatFrame = 0;

function addReplyText(node, text) {
  replyText.set(node, (replyText.get(node) || '') + text);
  toFormat.add(node);
  if (!formatFrame) formatFrame = requestAnimationFrame(formatReplies);
}

function formatReplies() {
  formatFrame = 0;
  for (const node of toFormat) {
    const text = replyText.get(node) || '';
    node.replaceChildren(window.Markdown ? window.Markdown.render(text) : text);
  }
  toFormat.clear();
  followEnd();
}

function render(u) {
  switch (u.sessionUpdate) {
    case 'agent_message_chunk': {
      thoughtEl = null;
      if (!agentEl) agentEl = append(el('div', 'msg agent md'));
      addReplyText(agentEl, textOf(u.content));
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
  const card = el('div', 'permission app-look');
  card.append(el('div', 'title', `Allow ${prettyTool(call.title)}?`));
  // All of what the tool would be given, never a part of it: what is agreed to has to be there to read.
  let given = null;
  if (call.rawInput) {
    given = el('div', 'detail given', JSON.stringify(call.rawInput, null, 1));
    given.tabIndex = 0; // so it can be scrolled from the keyboard
    card.append(given);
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
  // Only now that it is laid out: does it all fit in the box?
  if (given && given.scrollHeight > given.clientHeight) given.after(el('div', 'more', 'There is more: scroll the box to see all of it.'));
}

// ---- Images
//
// A screenshot or picture can go with a message: paste it (Ctrl+V) or drop it on the panel. It waits
// as a thumbnail above the text box until the message is sent, and a click on the thumbnail removes it.
// Big pictures are scaled down here first, to at most 1568 pixels on the long side (what Claude reads
// at full detail; others are similar), so they are quick to send and cost the AI less.
const MAX_IMAGES = 5; // the core allows the same
const MAX_EDGE = 1568;
const MAX_FILE_BYTES = 20 * 1024 * 1024;
const KEEP_AS_IS_BYTES = 2 * 1024 * 1024; // a small PNG or JPEG that needs no scaling is sent untouched
const IMAGE_TYPES = ['image/png', 'image/jpeg', 'image/gif', 'image/webp'];
const attachmentsEl = $('attachments');
let attachments = []; // { mime, data (base64), url (data URL, for the thumbnails) }

function readAsDataUrl(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });
}

/** An image file as something to send: scaled down when it is big, and always PNG or JPEG. */
async function prepareImage(file) {
  const bitmap = await createImageBitmap(file);
  try {
    const scale = Math.min(1, MAX_EDGE / Math.max(bitmap.width, bitmap.height));
    let url = null;
    if (scale === 1 && (file.type === 'image/png' || file.type === 'image/jpeg') && file.size <= KEEP_AS_IS_BYTES) {
      url = await readAsDataUrl(file);
    } else {
      const canvas = document.createElement('canvas');
      canvas.width = Math.max(1, Math.round(bitmap.width * scale));
      canvas.height = Math.max(1, Math.round(bitmap.height * scale));
      const ctx = canvas.getContext('2d');
      // Photos stay JPEG. Screenshots and everything else become PNG, which keeps text sharp.
      if (file.type !== 'image/jpeg') {
        ctx.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
        url = canvas.toDataURL('image/png');
      }
      // A JPEG, or a PNG that came out very large: JPEG, drawn on white (JPEG has no transparency).
      if (!url || url.length > 4 * 1024 * 1024) {
        ctx.fillStyle = '#ffffff';
        ctx.fillRect(0, 0, canvas.width, canvas.height);
        ctx.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
        url = canvas.toDataURL('image/jpeg', 0.9);
      }
    }
    const comma = url.indexOf(',');
    const mime = url.slice(5, url.indexOf(';')); // "data:image/png;base64,…"
    return { mime, data: url.slice(comma + 1), url };
  } finally {
    bitmap.close();
  }
}

function attachNote(text) {
  append(el('div', 'msg notice', text));
}

async function addImages(fileList) {
  const files = [...fileList];
  const images = files.filter((f) => IMAGE_TYPES.includes(f.type));
  if (files.length && !images.length) {
    attachNote('Only pictures can be added: PNG, JPEG, GIF or WebP.');
    return;
  }
  for (const file of images) {
    if (attachments.length >= MAX_IMAGES) {
      attachNote(`A message can carry up to ${MAX_IMAGES} images.`);
      break;
    }
    const name = file.name ? `“${file.name}”` : 'That image';
    if (file.size > MAX_FILE_BYTES) {
      attachNote(`${name} is too large to add (over 20 MB).`);
      continue;
    }
    try {
      attachments.push(await prepareImage(file));
      renderAttachments();
    } catch (_) {
      attachNote(`${name} couldn’t be read as a picture.`);
    }
  }
}

function renderAttachments() {
  attachmentsEl.hidden = attachments.length === 0;
  attachmentsEl.replaceChildren(
    ...attachments.map((image, i) => {
      const thumb = el('button', 'thumb');
      thumb.type = 'button';
      thumb.title = 'Remove this image';
      thumb.setAttribute('aria-label', `Remove image ${i + 1}`);
      const img = el('img');
      img.src = image.url;
      img.alt = '';
      thumb.append(img);
      thumb.onclick = () => {
        attachments.splice(i, 1);
        renderAttachments();
        input.focus();
      };
      return thumb;
    }),
  );
}

// Paste: anywhere in the panel, except in the AI settings and the model modal (their fields take
// text, API keys among them). Copying from a web page can carry a picture and its text together;
// then the text still pastes as usual and the picture is added as well.
document.addEventListener('paste', (e) => {
  if (modalPane || !e.clipboardData) return;
  const files = [...e.clipboardData.files].filter((f) => f.type.startsWith('image/'));
  if (!files.length) return;
  if (!e.clipboardData.types.includes('text/plain')) e.preventDefault();
  addImages(files);
});

// Drop: anywhere on the panel. A file dropped on a web page opens in its place by default, which
// would replace the panel, so every file drop is stopped here, whether or not it is an image.
const draggingFiles = (e) => [...(e.dataTransfer?.types || [])].includes('Files');
document.addEventListener('dragover', (e) => {
  if (!draggingFiles(e)) return;
  e.preventDefault();
  e.dataTransfer.dropEffect = modalPane ? 'none' : 'copy';
  if (!modalPane) composer.classList.add('dropping');
});
document.addEventListener('dragleave', (e) => {
  if (!e.relatedTarget) composer.classList.remove('dropping'); // it left the panel
});
document.addEventListener('drop', (e) => {
  if (!draggingFiles(e)) return;
  e.preventDefault();
  composer.classList.remove('dropping');
  if (!modalPane) {
    addImages(e.dataTransfer.files);
    input.focus();
  }
});

/** The user's message in the conversation: the words, and under them the images that went with it. */
function userMessage(text, images) {
  const msg = el('div', 'msg user', text);
  if (images.length) {
    const row = el('div', 'msg-images');
    for (const image of images) {
      const img = el('img');
      img.src = image.url;
      img.alt = 'Attached image';
      row.append(img);
    }
    msg.append(row);
  }
  return msg;
}

// Sends what is typed and added. Given a message of its own (the follow-up after Allow, an example
// that was clicked), it sends that alone: the user may be in the middle of the next one.
async function send(own) {
  const typed = own === undefined;
  const text = (own ?? input.value).trim();
  const images = typed ? attachments : [];
  if ((!text && !images.length) || busy) return;
  if (agentState === 'unconfigured') {
    if (!log.querySelector('.setup-card')) append(setupCard());
    return;
  }
  if (typed) {
    input.value = '';
    autosize();
    attachments = [];
    renderAttachments();
  }
  agentEl = null;
  thoughtEl = null;
  following = true; // sending is the user going back to the end
  if (log.querySelector('.msg')) append(el('hr', 'divider'));
  append(userMessage(text, images));
  // The message goes to the conversation, so any start report gives way to it (see setBusy).
  startupPinned = false;
  if (startup?.state === 'failed') startupClosed = true;
  if (startup?.state === 'running') startupGaveWay = true;
  requestActive = true;
  setBusy(true);
  startWorking();
  try {
    await invoke('acp_prompt', { text, images: images.map(({ mime, data }) => ({ mime, data })) });
  } catch (err) {
    stopWorking();
    append(el('div', 'msg error', String(err)));
    requestActive = false;
    setBusy(false);
    // Nothing was sent (for example the AI can't see images): give the words and images back,
    // unless something new has been typed or added since.
    if (!input.value.trim()) {
      input.value = text;
      autosize();
    }
    if (typed && !attachments.length) {
      attachments = images;
      renderAttachments();
    }
  }
}

// The text box is as tall as its text, up to this (the same as `max-height` in the stylesheet).
const INPUT_MAX_HEIGHT = 200;

function autosize() {
  input.style.height = 'auto';
  // `scrollHeight` leaves the border out, but the box's height (border-box) includes it: without
  // this the box is 2px too short and shows a scroll bar as soon as two lines fill it.
  const border = input.offsetHeight - input.clientHeight;
  const wanted = input.scrollHeight + border;
  input.style.height = Math.min(wanted, INPUT_MAX_HEIGHT) + 'px';
  // A scroll bar only once it has stopped growing.
  input.style.overflowY = wanted > INPUT_MAX_HEIGHT ? 'auto' : 'hidden';
}

input.addEventListener('input', autosize);
input.addEventListener('keydown', (e) => {
  if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
    e.preventDefault();
    send();
  }
});
// One button, Send or Stop. The second click of a double-click is ignored, so double-clicking Send
// doesn't stop the request it just sent.
sendBtn.addEventListener('click', (e) => {
  if (!busy) send();
  else if (e.detail < 2) stop();
});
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
  loadHeld(); // a question still waiting comes back
});
document.querySelectorAll('[data-example]').forEach((li) =>
  li.addEventListener('click', () => send(li.textContent)),
);

$('close').addEventListener('click', () => invoke('command_bar_hide').catch(() => {}));

// The name of a note in an answer is a button (markdown.js). The core shows the note in the notes view and,
// when the interface has no way to open one (it has to register with appStatus.onOpenNote), draws the note
// itself over the page, so a click always shows the note. The only thing to say here is that it is gone.
// One handler on the conversation, so it holds while a reply is drawn again.
log.addEventListener('click', async (e) => {
  const button = e.target instanceof Element ? e.target.closest('button[data-note]') : null;
  if (!button || !log.contains(button)) return;
  try {
    const result = await invoke('note_open', { id: button.dataset.note });
    if (result === 'missing') {
      append(el('div', 'msg notice', 'That note isn’t there any more. If you deleted it, File, Trash has it.'));
    }
  } catch (err) {
    append(el('div', 'msg error', String(err)));
  }
});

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
      else if (modalPane === 'stopped') closeStoppedPane();
      else closeModelPane();
    } else if (!startupEl.hidden && (startupPinned || startup?.state === 'failed')) {
      e.preventDefault();
      closeStartup(); // a report that can be closed (not a start still going on its own)
    } else if (busy) {
      e.preventDefault();
      stop();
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

// The agent's events have names only this panel is told (`acp:<key>:update` and so on, with a
// key made fresh each time the app starts). The notes page shares this window, and Tauri gives an
// event to every page that listens for its name, so under fixed names the AI-written UI could read
// the conversation. Listen first, then ask for the current state, so nothing in between is missed.
async function listenToAgent() {
  try {
    const prefix = await invoke('acp_subscribe');
    const on = (name, handler) => listen(prefix + name, (e) => handler(e.payload));
    await Promise.all([
      on('update', render),
      on('status', setStatus),
      on('permission', showPermission),
      on('notice', (text) => {
        // With the model and level modal open the conversation is out of sight, so a problem with a
        // change (for example "wait for the agent to finish") is shown there.
        if (modalPane === 'model') {
          paneNote = String(text);
          showModelPane();
        } else append(el('div', 'msg notice', String(text)));
      }),
      on('done', (p) => {
        stopWorking();
        agentEl = null;
        thoughtEl = null;
        p = p || {};
        if (p.error) append(el('div', 'msg error', p.error));
        else if (p.stopReason === 'cancelled') {
          append(el('div', 'msg notice', p.undoable === false ? 'Stopped. Nothing in the app had changed yet.' : 'Stopped.'));
        }
        requestActive = false;
        setBusy(false);
        // `undoable` is only there when the user pressed Stop: nothing is to follow on by itself.
        if (p.undoable !== undefined) afterDone = null;
        if (p.undoable) showStoppedPane();
        if (afterDone) {
          const message = afterDone;
          afterDone = null;
          send(message);
        }
      }),
      on('options', renderOptions),
      on('startup', setStartup),
      on('consent', showConsent),
      on('held', showHeld),
    ]);
  } catch (e) {
    append(el('div', 'msg error', `The AI panel couldn’t connect to the app: ${e}`));
  }
  invoke('acp_status').then(setStatus).catch(() => {});
  loadOptions();
  loadStartup(); // the AI starts as the panel opens, often before this page is listening
  loadHeld(); // the panel may have been opened to ask this
}

const loadStartup = () => invoke('acp_startup').then(setStartup).catch(() => {});

listen('command-bar:shown', () => {
  input.focus();
  takePrefill();
  // The AI may have been connected on the setup screen since last time.
  invoke('acp_status').then(setStatus).catch(() => {});
  loadOptions(); // the panel may have missed the event while it was closed
  loadStartup();
  loadHeld();
});

listenToAgent();
takePrefill();
input.focus();
