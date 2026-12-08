// The "connect an AI" screens: the AI you already have, what was found on this
// computer, and the forms to add another. Shared by the welcome/setup page
// (onboarding.js) and the AI panel's own settings view (command-bar.js), so both
// behave the same. Everything here is plain DOM code; text that comes from outside
// (model names, error messages) is only ever inserted as text.
//
// Each page makes one with `AiConnect.create({...})`, gives it the privileged `call`
// function (see onboarding.rs for who may call what), and shows whatever `view()`
// returns. The screen changes by calling `rerender`, and the page calls `view()` again.
(() => {
  // ---------------------------------------------------------------- helpers

  function h(tag, props, ...kids) {
    const el = document.createElement(tag);
    let value;
    for (const [k, v] of Object.entries(props || {})) {
      if (v == null || v === false) continue;
      if (k === 'class') el.className = v;
      else if (k === 'value') value = v;
      else if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
      else if (['checked', 'disabled', 'selected', 'open'].includes(k)) el[k] = true;
      else el.setAttribute(k, v === true ? '' : v);
    }
    for (const kid of kids.flat(Infinity)) {
      if (kid == null || kid === false) continue;
      el.append(kid.nodeType ? kid : document.createTextNode(String(kid)));
    }
    if (value !== undefined) el.value = value; // after <option> children exist
    return el;
  }

  const btn = (label, onclick, cls = '') => h('button', { class: `btn ${cls}`.trim(), type: 'button', onclick }, label);
  const linkBtn = (label, onclick) => h('button', { class: 'link', type: 'button', onclick }, label);

  const ARMED_FOR_MS = 5000; // the second click has to come within this long...
  const SETTLE_MS = 700; // ...but not in the same moment: a double-click counts as one click

  /** A word that removes something for good, or replaces what is there, so it asks to be clicked twice. */
  function twiceBtn(label, again, action, cls = 'small danger') {
    let armedAt = 0;
    let timer = null;
    const disarm = () => {
      armedAt = 0;
      button.textContent = label;
    };
    const button = btn(label, () => {
      if (!armedAt) {
        armedAt = Date.now();
        button.textContent = again;
        timer = setTimeout(disarm, ARMED_FOR_MS);
        return;
      }
      if (Date.now() - armedAt < SETTLE_MS) return;
      clearTimeout(timer);
      disarm();
      action();
    }, cls);
    return button;
  }

  function toast(text) {
    const t = h('div', { class: 'toast' }, text);
    document.body.append(t);
    setTimeout(() => t.remove(), 2600);
  }

  function setStatus(el, kind, text, ...extra) {
    el.className = `status ${kind}`;
    el.replaceChildren(kind === 'busy' ? h('span', { class: 'spinner' }) : '', h('span', {}, text), ...extra);
  }

  const hostOf = (url) => {
    try {
      return new URL(url).host;
    } catch {
      return url;
    }
  };

  /** Split an argument string on spaces, keeping "quoted parts" together. */
  function splitArgs(text) {
    return [...text.matchAll(/"([^"]*)"|(\S+)/g)].map((m) => m[1] ?? m[2]);
  }

  // ---------------------------------------------------------------- the screens

  /**
   * options:
   *   call(op, args)   runs a privileged operation in the core
   *   rerender()       the screen changed: the page should show `view()` again
   *   heading()        nodes to put above the list of AIs (optional)
   *   footer(active)   nodes for the actions row under the list (optional)
   *   onConnected()    an AI was saved and is now in use
   *   onChange()       an AI was switched to or removed (optional)
   */
  function create({ call, rerender, heading, footer, onConnected, onChange }) {
    const state = {
      overview: null, // providers and templates from the core
      detection: null, // what was found on this computer
      form: null, // the provider form being filled in, if any
    };

    const template = (id) => state.overview?.templates.find((t) => t.id === id);
    const active = () => state.overview?.providers.find((p) => p.active);
    const openUrl = (url) => call('open_external', { url }).catch((e) => toast(String(e)));
    const showList = () => {
      state.form = null;
      rerender();
    };

    /** Fetch the saved AIs, and forget what was found on this computer. */
    async function load() {
      state.detection = null;
      state.overview = await call('overview');
      return state.overview;
    }

    /** Back to the list of AIs. */
    function reset() {
      state.form = null;
    }

    function view() {
      if (!state.overview) return h('div', { class: 'page' }, h('p', { class: 'muted' }, 'Loading…'));
      if (state.form) return state.form.kind === 'cli' ? cliFormView() : apiFormView();
      return listView();
    }

    // ---- the list

    function listView() {
      const page = h('div', { class: 'page wide' }, heading ? heading() : null);
      const mine = h('div');
      const found = h('div', { class: 'cards' }, h('div', { class: 'skeleton' }), h('div', { class: 'skeleton' }));
      // On a wide setup page "Your notes" stands to the right; the AI panel keeps one column.
      page.append(
        h(
          'div',
          { class: 'columns sections' },
          mine,
          notesView(),
          h('div', {}, h('h2', {}, 'Found on this computer'), found),
          h('div', {}, h('h2', {}, 'Add another'), addGrid()),
        ),
      );
      const actions = footer ? footer(active()) : null;
      if (actions) page.append(h('div', { class: 'actions' }, actions));
      fillMine(mine);
      loadDetection().then(() => {
        // Still showing this list (not a form, not another page)?
        if (!state.form && found.isConnected) fillFound(found);
      });
      return page;
    }

    // ---- whether an AI may read the notes
    //
    // Asking the AI about what is in the notes means it is given their text. With a model on this
    // computer that goes nowhere; with an online AI it goes to that service. The user decides, here
    // and in the card the AI panel shows the first time an AI needs it (command-bar.js). The core
    // checks the choice every time a note is read (mcp/tools.rs), so nothing has to restart.
    const NOTES_CHOICES = [
      ['ask', 'Ask first, except local AI'],
      ['allow', 'Any AI I connect'],
      ['deny', 'No AI'],
    ];
    const NOTES_HINTS = {
      ask: 'An AI running on this computer (an Ollama model, say) can read your notes to answer questions, and nothing leaves the computer. Any other AI, including an Ollama cloud model, asks you first, in the AI panel, the first time it needs to.',
      allow: 'Any AI you connect can read your notes to answer questions. The text of the notes it looks at is sent to that AI.',
      deny: 'No AI can read your notes. You can still ask your AI to change the app.',
    };

    function notesView() {
      const current = () => (NOTES_HINTS[state.overview?.notes_access] ? state.overview.notes_access : 'ask');
      const select = h(
        'select',
        { id: 'notes-access', 'aria-label': 'Let the AI read my notes', 'aria-describedby': 'notes-access-hint', value: current() },
        NOTES_CHOICES.map(([value, label]) => h('option', { value }, label)),
      );
      const hint = h('div', { class: 'hint', id: 'notes-access-hint' }, NOTES_HINTS[current()]);
      select.addEventListener('change', async () => {
        const wanted = select.value;
        select.disabled = true;
        try {
          const saved = await call('set_notes_access', { mode: wanted });
          state.overview.notes_access = saved.notes_access;
          hint.textContent = NOTES_HINTS[current()];
          toast('Saved');
        } catch (e) {
          select.value = current(); // back to what is really in force
          toast(String(e));
        } finally {
          select.disabled = false;
        }
      });
      return h(
        'div',
        { class: 'aside' },
        h('h2', {}, 'Your notes'),
        h('p', { class: 'lead muted small' }, 'Ask your AI what your notes say, for example what you wrote last week or which tasks are open.'),
        h('div', { class: 'field' }, h('label', { for: 'notes-access' }, 'Let the AI read my notes'), select, hint),
      );
    }

    function fillMine(box) {
      const list = state.overview?.providers || [];
      if (!list.length) return;
      box.append(h('h2', {}, 'Your AI'));
      for (const p of list) {
        box.append(
          h(
            'div',
            { class: 'panel' },
            h(
              'div',
              { class: 'row' },
              h(
                'div',
                { class: 'grow' },
                h('div', { class: 'title' }, p.label, p.active ? h('span', { class: 'badge ok' }, 'In use') : ''),
                h('div', { class: 'detail' }, p.detail),
              ),
              p.active ? '' : btn('Use', () => activate(p.name), 'small'),
              twiceBtn('Remove', 'Click again to remove', () => remove(p)),
            ),
          ),
        );
      }
    }

    async function activate(name) {
      try {
        state.overview = await call('set_active', { name });
        onChange?.();
        rerender();
      } catch (e) {
        toast(String(e));
      }
    }

    async function remove(p) {
      try {
        state.overview = await call('remove_provider', { name: p.name });
        toast(`Removed ${p.label}`);
        onChange?.();
        rerender();
      } catch (e) {
        toast(String(e));
      }
    }

    async function loadDetection() {
      if (state.detection) return;
      try {
        state.detection = await call('detect');
      } catch {
        state.detection = { ollama: {}, lmstudio: {}, clis: [], env_keys: [] };
      }
    }

    function addGrid() {
      const tiles = (state.overview?.templates || []).map((t) =>
        h(
          'button',
          { class: 'tile', type: 'button', onclick: () => openApiForm(t) },
          h('span', { class: 'name' }, t.label, t.local ? h('span', { class: 'badge local' }, 'private') : ''),
          h('span', { class: 'sub' }, t.blurb),
        ),
      );
      tiles.push(
        h(
          'button',
          { class: 'tile', type: 'button', onclick: () => openApiForm(null) },
          h('span', { class: 'name' }, 'Other service'),
          h('span', { class: 'sub' }, 'Any service with an OpenAI-compatible API: your own server, Together, Mistral, DeepSeek…'),
        ),
        h(
          'button',
          { class: 'tile', type: 'button', onclick: () => openCliForm() },
          h('span', { class: 'name' }, 'Command-line agent'),
          h('span', { class: 'sub' }, 'Claude Code, Gemini CLI, Codex or any agent that speaks ACP.'),
        ),
      );
      return h('div', { class: 'grid add-grid' }, tiles);
    }

    // ---- what was found on this computer

    function foundCard(title, badges, body) {
      return h('div', { class: 'panel found' }, h('div', { class: 'row' }, h('div', { class: 'grow' }, h('div', { class: 'title' }, title, badges))), body);
    }

    function fillFound(box) {
      const d = state.detection;
      const cards = [];
      if (d.ollama?.running) cards.push(localServerCard('Ollama', d.ollama, 'ollama'));
      else if (d.ollama?.installed)
        cards.push(
          foundCard('Ollama', h('span', { class: 'badge warn' }, 'installed, not running'), h('div', { class: 'extra' }, h('span', { class: 'muted' }, 'Start Ollama, then '), linkBtn('check again', recheck))),
        );
      if (d.lmstudio?.running) cards.push(localServerCard('LM Studio', d.lmstudio, 'lmstudio'));
      for (const cli of d.clis || []) if (cli.found) cards.push(cliCard(cli));
      for (const key of d.env_keys || []) {
        const t = template(key.template);
        if (!t) continue;
        cards.push(
          foundCard(
            `${t.label} key`,
            h('span', { class: 'badge' }, key.env),
            h(
              'div',
              { class: 'extra row' },
              h('div', { class: 'grow muted small' }, `Your ${key.env} environment variable is set. The key stays where it is; the app reads it when needed.`),
              btn('Use it', () => openApiForm(t, { api_key_env: key.env }), 'small primary'),
            ),
          ),
        );
      }
      box.replaceChildren(
        ...(cards.length
          ? cards
          : [
              h(
                'div',
                { class: 'note' },
                'No local AI found yet. Choose a service below, or install ',
                linkBtn('Ollama', () => openUrl('https://ollama.com/download')),
                ' to run models on your own computer for free. ',
                linkBtn('Check again', recheck),
              ),
            ]),
      );
    }

    function recheck() {
      state.detection = null;
      rerender();
    }

    function localServerCard(label, server, templateId) {
      if (!server.models.length) {
        return foundCard(
          label,
          h('span', { class: 'badge ok' }, 'running'),
          h(
            'div',
            { class: 'extra' },
            h('span', { class: 'muted' }, `${label} is running but has no models yet. Download one that supports tools, for example `),
            h('code', {}, 'ollama pull qwen3'),
            h('span', { class: 'muted' }, ', then '),
            linkBtn('check again', recheck),
          ),
        );
      }
      return foundCard(
        label,
        [h('span', { class: 'badge ok' }, 'running'), h('span', { class: 'badge local' }, 'private & free')],
        localPicker(label, server, templateId),
      );
    }

    /** The server's models and a button that tests the chosen one, then saves it as the AI to use. */
    function localPicker(label, server, templateId, selected) {
      const t = template(templateId);
      const status = h('div');
      const note = (m) => (m.cloud ? '  (runs on Ollama’s servers)' : m.tools === false ? '  (no tool support)' : '');
      const select = h(
        'select',
        { 'aria-label': `${label} model`, value: server.models.some((m) => m.name === selected) ? selected : null },
        server.models.map((m) => h('option', { value: m.name }, m.name + note(m))),
      );
      const use = btn(`Use ${label}`, () =>
        connect(
          { name: templateId, label, protocol: t.protocol, base_url: t.base_url, model: select.value },
          status,
          use,
        ),
        'small primary',
      );
      return h('div', { class: 'extra' }, h('div', { class: 'row' }, h('div', { class: 'grow' }, select), use), status);
    }

    function cliCard(cli) {
      const status = h('div');
      // The app can only make Claude Code ask, and only recognises its requests as being for the app.
      const asks = cli.id === 'claude'
        ? 'Changing this app needs no OK from you. It asks before running commands or changing other files, unless your Claude Code settings already allow that.'
        : `${cli.label}’s own settings decide when it asks before doing something.`;
      const use = btn(`Use ${cli.label}`, async () => {
        use.disabled = true;
        try {
          state.overview = await call('save_provider', { name: cli.id, kind: 'cli', activate: true });
          onConnected();
        } catch (e) {
          setStatus(status, 'bad', String(e));
          use.disabled = false;
        }
      }, 'small primary');
      return foundCard(
        cli.label,
        h('span', { class: 'badge ok' }, 'installed'),
        h('div', { class: 'extra' }, h('div', { class: 'row' }, h('div', { class: 'grow muted small' }, `Uses your existing login. ${asks} Whether it may read your notes is your choice under Your notes.`), use), status),
      );
    }

    // ---- connecting

    async function connect(spec, statusEl, button) {
      if (button) button.disabled = true;
      setStatus(statusEl, 'busy', 'Testing the connection… (a local model can take a moment to load)');
      const target = {
        name: spec.name,
        protocol: spec.protocol,
        base_url: spec.base_url,
        model: spec.model,
        api_key: spec.api_key || null,
        api_key_env: spec.api_key_env || null,
        context_length: spec.context_length || null,
      };
      try {
        const test = await call('test_provider', target);
        // Cancel, Back or Close took the screen away while it was being tested: connect nothing.
        if (!statusEl.isConnected) return false;
        if (!test.ok) {
          setStatus(statusEl, 'bad', test.message, h('span', {}, ' '), linkBtn('Save anyway', () => save(spec, statusEl)));
          return false;
        }
        await save(spec, statusEl);
        return true;
      } catch (e) {
        setStatus(statusEl, 'bad', String(e));
        return false;
      } finally {
        if (button) button.disabled = false;
      }
    }

    async function save(spec, statusEl) {
      try {
        state.overview = await call('save_provider', {
          name: spec.name,
          kind: 'api',
          label: spec.label,
          protocol: spec.protocol || null,
          base_url: spec.base_url,
          model: spec.model,
          api_key: spec.api_key || null,
          api_key_env: spec.api_key_env || null,
          context_length: spec.context_length || null,
          activate: true,
        });
        state.detection = null;
        onConnected();
      } catch (e) {
        setStatus(statusEl, 'bad', String(e));
      }
    }

    // ---- API provider form

    function openApiForm(tpl, extra = {}) {
      state.form = {
        kind: 'api',
        tpl,
        name: tpl ? tpl.id : 'custom',
        label: tpl ? tpl.label : 'My AI service',
        protocol: tpl ? tpl.protocol : 'openai',
        base_url: tpl ? tpl.base_url : '',
        model: '',
        api_key: '',
        api_key_env: extra.api_key_env || null,
        context_length: '',
        models: [],
      };
      rerender();
    }

    function formSpec(f) {
      return {
        name: f.name.trim(),
        label: f.label.trim(),
        protocol: f.protocol,
        base_url: f.base_url.trim(),
        model: f.model.trim(),
        api_key: f.api_key.trim(),
        api_key_env: f.useEnv ?? f.api_key_env ? f.api_key_env : null,
        context_length: f.context_length ? Number(f.context_length) : null,
      };
    }

    function apiFormView() {
      const f = state.form;
      const t = f.tpl;
      const needsKey = t ? t.needs_key : true;
      const local = t ? t.local : false;
      const stored = state.overview.providers.find((p) => p.name === f.name && p.kind === 'api');
      const field = (label, control, hint) =>
        h('div', { class: 'field' }, h('label', {}, label), control, hint ? h('div', { class: 'hint' }, hint) : '');
      const bind = (key) => (e) => {
        f[key] = e.target.value;
      };

      const status = h('div');
      const modelHint = h('div', { class: 'hint' }, '');
      const datalist = h('datalist', { id: 'model-options' });
      const modelInput = h('input', { type: 'text', list: 'model-options', value: f.model, placeholder: t?.model_hint || 'model name', oninput: bind('model') });

      const fillModels = () => {
        const ollama = state.detection?.ollama;
        const flagged = f.protocol === 'ollama' && ollama?.running ? new Map(ollama.models.map((m) => [m.name, m.tools])) : new Map();
        datalist.replaceChildren(
          ...f.models.map((m) => h('option', { value: m }, flagged.get(m) === false ? `${m} (no tool support)` : null)),
        );
      };
      const loadModels = async () => {
        modelHint.textContent = 'Loading models…';
        try {
          f.models = await call('list_models', { ...formSpec(f), name: stored?.name || null, model: null });
          fillModels();
          modelHint.textContent = f.models.length
            ? `${f.models.length} models available. Pick one or type a name.`
            : 'The service listed no models. Type the model name.';
          if (!f.model && f.models.length === 1) {
            f.model = f.models[0];
            modelInput.value = f.model;
          }
        } catch (e) {
          modelHint.textContent = `Couldn't load the model list (${e}). You can still type a model name.`;
        }
      };

      const keyInput = h('input', {
        type: 'password',
        placeholder: stored?.has_key ? 'Saved. Leave empty to keep it' : 'Paste your API key',
        autocomplete: 'off',
        spellcheck: 'false',
        oninput: (e) => {
          f.api_key = e.target.value;
          clearTimeout(f.keyTimer);
          if (f.api_key.trim().length >= 8) f.keyTimer = setTimeout(loadModels, 700);
        },
      });

      const advanced = h(
        'details',
        {},
        h('summary', {}, 'Advanced'),
        field('Name', h('input', { type: 'text', value: f.name, oninput: bind('name') }), 'Used as the identifier in config.toml: lowercase letters, digits, - and _.'),
        field('Display name', h('input', { type: 'text', value: f.label, oninput: bind('label') })),
        field('Address', h('input', { type: 'text', value: f.base_url, oninput: bind('base_url'), placeholder: 'https://…/v1' }), 'The API address, usually ending in /v1.'),
        f.protocol === 'ollama'
          ? field('Context window (tokens)', h('input', { type: 'number', min: '2048', step: '1024', placeholder: '16384', value: f.context_length, oninput: bind('context_length') }), 'How much text the model can see at once. Ollama’s own default is small; 16384 works well for editing the app.')
          : '',
      );

      const connectBtn = btn('Connect', () => {
        const spec = formSpec(f);
        if (!spec.base_url) return setStatus(status, 'bad', 'Enter the service address under Advanced.');
        if (!spec.model) return setStatus(status, 'bad', 'Choose or type a model first.');
        connect(spec, status, connectBtn);
      }, 'primary');

      const page = h(
        'div',
        { class: 'page' },
        h('div', { class: 'back' }, linkBtn('Back to all options', showList)),
        h('h1', {}, t ? `Connect ${t.label}` : 'Connect another service'),
        h('p', { class: 'lead' }, t ? t.blurb : 'Any service that offers an OpenAI-compatible chat API will work.'),
      );

      if (!t) {
        page.append(
          field('Address', h('input', { type: 'text', value: f.base_url, oninput: bind('base_url'), placeholder: 'https://…/v1' }), 'The API address, usually ending in /v1.'),
          field('Name', h('input', { type: 'text', value: f.label, oninput: (e) => { f.label = e.target.value; f.name = e.target.value.toLowerCase().replace(/[^a-z0-9_-]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 32) || 'custom'; } })),
        );
      }
      if (needsKey) {
        const envChoice = f.api_key_env
          ? h('label', { class: 'check' }, h('input', { type: 'checkbox', checked: true, onchange: (e) => { f.useEnv = e.target.checked; keyInput.disabled = e.target.checked; if (e.target.checked) loadModels(); } }), h('span', {}, `Use the key from my ${f.api_key_env} environment variable`))
          : '';
        if (f.api_key_env) f.useEnv = true;
        page.append(
          field('API key', h('div', { class: 'inline' }, h('div', { style: 'flex:1' }, keyInput), t?.key_url ? btn('Get a key', () => openUrl(t.key_url), 'small') : ''), 'Stored in secrets.toml on this computer, never in the app’s UI files.'),
          envChoice,
        );
        if (f.api_key_env) keyInput.disabled = true;
      }
      page.append(
        field('Model', h('div', { class: 'inline' }, h('div', { style: 'flex:1' }, modelInput, datalist), btn('Load models', loadModels, 'small')), null),
        modelHint,
        advanced,
        h(
          'div',
          { class: 'note' },
          local
            ? 'This runs on your computer. Nothing leaves it.'
            : `Your requests and the app’s interface files go to ${hostOf(f.base_url || t?.base_url || '')}. Your notes don’t, unless you ask it about them: you are asked first, and the text of the notes it looks at goes there too.`,
        ),
        status,
        h('div', { class: 'actions' }, btn('Cancel', showList), connectBtn),
      );

      if (local || stored?.has_key || f.api_key_env) queueMicrotask(loadModels);
      return page;
    }

    // ---- command-line agent form

    function openCliForm() {
      state.form = { kind: 'cli', name: 'my-agent', command: '', args: '' };
      rerender();
    }

    function cliFormView() {
      const f = state.form;
      const status = h('div');
      const field = (label, control, hint) =>
        h('div', { class: 'field' }, h('label', {}, label), control, hint ? h('div', { class: 'hint' }, hint) : '');
      const bind = (key) => (e) => {
        f[key] = e.target.value;
      };
      const saveBtn = btn('Save & use', async () => {
        if (!f.command.trim()) return setStatus(status, 'bad', 'Enter the command that starts the agent.');
        saveBtn.disabled = true;
        try {
          state.overview = await call('save_provider', {
            name: f.name.trim(),
            kind: 'cli',
            command: f.command.trim(),
            args: splitArgs(f.args),
            activate: true,
          });
          onConnected();
        } catch (e) {
          setStatus(status, 'bad', String(e));
          saveBtn.disabled = false;
        }
      }, 'primary');
      return h(
        'div',
        { class: 'page' },
        h('div', { class: 'back' }, linkBtn('Back to all options', showList)),
        h('h1', {}, 'Command-line agent'),
        h('p', { class: 'lead' }, 'Any coding agent that speaks the Agent Client Protocol (ACP) over standard input and output.'),
        field('Name', h('input', { type: 'text', value: f.name, oninput: bind('name') }), 'Lowercase letters, digits, - and _.'),
        field('Command', h('input', { type: 'text', value: f.command, oninput: bind('command'), placeholder: 'for example: my-agent' })),
        field('Arguments', h('input', { type: 'text', value: f.args, oninput: bind('args'), placeholder: 'for example: --acp' }), 'Separate with spaces; use "quotes" around anything that contains a space.'),
        h('div', { class: 'note' }, 'The agent runs with your user permissions, and its own settings decide when it asks before doing something. Whether it may read your notes is your choice under Your notes.'),
        status,
        h('div', { class: 'actions' }, btn('Cancel', showList), saveBtn),
      );
    }

    // For the Set Up Ollama screen, which has its own page around the same model list.
    const ollamaPicker = (server, selected) => localPicker('Ollama', server, 'ollama', selected);

    return { view, load, reset, active, ollamaPicker };
  }

  Object.defineProperty(window, 'AiConnect', {
    value: Object.freeze({ h, btn, linkBtn, twiceBtn, toast, setStatus, create, ARMED_FOR_MS, SETTLE_MS }),
    writable: false,
    configurable: false,
  });
})();
