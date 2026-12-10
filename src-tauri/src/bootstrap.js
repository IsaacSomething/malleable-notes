// Immutable bootstrap injected by the Rust core before any page script runs.
// It provides the data and status SDKs, error telemetry for AI self-healing, state
// preservation across hot reloads, and the escape-hatch keyboard shortcuts.
(() => {
  if (window.__MALLEABLE_BOOTSTRAP__) return;
  Object.defineProperty(window, '__MALLEABLE_BOOTSTRAP__', { value: true });

  const CONFIG = /*__MALLEABLE_CONFIG__*/ { hotkeys: {} };
  const rawWarn = console.warn.bind(console);

  // Tauri internals are captured lazily, so load order doesn't matter, and
  // kept once found, so page code overwriting the global can't break us.
  let internals = null;
  const invoke = (cmd, args, options) => {
    internals = internals || window.__TAURI_INTERNALS__;
    if (!internals || typeof internals.invoke !== 'function') {
      return Promise.reject(new Error('Tauri IPC is not available'));
    }
    return internals.invoke(cmd, args, options);
  };

  // `attachment:<id>` (as a note's text has it) or the bare id.
  const attachmentId = (ref) => String(ref ?? '').replace(/^attachment:/, '');
  // The most the core takes (attachments.rs); checked here too, before the file is read.
  const MAX_ATTACHMENT = 50 * 1024 * 1024;
  const attach = async (itemId, file, name) => {
    if (!(file instanceof Blob)) throw new TypeError('attach needs a File or a Blob');
    if (file.size > MAX_ATTACHMENT) throw new Error("a file over 50 MB can't be attached");
    const bytes = new Uint8Array(await file.arrayBuffer());
    return invoke('attachment_add', bytes, {
      headers: {
        'x-item-id': String(itemId),
        'x-name': encodeURIComponent(name || file.name || ''),
        'x-type': file.type || '',
      },
    });
  };

  // Speech to text, with the model the user set up under AI, Local Models (voice.rs). `wav` is a
  // recording as a WAV file; the answer is its text. The page can't choose the model, a program or an
  // address: it only hands over the sound, and the model runs on this computer.
  const MAX_RECORDING = 25 * 1024 * 1024; // the most the core takes
  const transcribe = async (wav) => {
    if (!(wav instanceof Blob)) throw new TypeError('transcribe needs a Blob: the recording as a WAV file');
    if (wav.size > MAX_RECORDING) throw new Error("a recording over 25 MB can't be turned into text");
    return invoke('voice_transcribe', new Uint8Array(await wav.arrayBuffer()));
  };

  // Reading aloud, with the voice the user set up under AI, Local Models (speech.rs). The answer is the
  // text spoken, as a WAV `Blob` a page plays with `new Audio(URL.createObjectURL(blob))`. The page can't
  // choose the model, a program or an address; it may pick one of the voices `speechVoices()` lists, and a
  // speed from 0.5 to 2. The core takes about 5,000 characters at a time, one text at a time.
  const speak = async (text, options = {}) => {
    const bytes = await invoke('speech_speak', {
      text: String(text ?? ''),
      voice: options?.voice == null ? null : String(options.voice),
      speed: Number.isFinite(options?.speed) ? options.speed : null,
    });
    return new Blob([bytes], { type: 'audio/wav' });
  };

  // 1. Data SDK. Frozen and non-writable so generated code can't clobber it.
  const api = Object.freeze({
    list: (filter = {}) => invoke('items_list', { filter }),
    get: (id) => invoke('items_get', { id }),
    upsert: (item) => invoke('items_upsert', { item }),
    // Moves the item to the Trash. Only the app's own Trash screen restores or erases it.
    remove: (id) => invoke('items_delete', { id }),
    // Shows the app's own screen of a note's earlier versions (with no id, of all notes).
    showHistory: (id) => invoke('menu_action', { id: id ? `file.history:${id}` : 'file.history' }),
    search: (query, options) => invoke('items_search', { query: String(query ?? ''), options: options ?? null }),
    revert: (steps = 1) => invoke('ui_revert', { steps }),
    // Files kept with a note. A page can add and show them, not remove them.
    attach,
    attachments: (itemId) => invoke('attachments_list', { itemId: String(itemId) }),
    openAttachment: (ref) => invoke('attachment_open', { id: attachmentId(ref) }),
    // Speech to text with the user's own model: only while appStatus.get() says `voice` is not null.
    transcribe,
    // Reading aloud with the user's own voice model: only while appStatus.get() says `speech` is not null.
    speak,
    speechVoices: () => invoke('speech_voices'),
    // Not data, but what code needs when a link isn't an <a href>: see 6, below.
    openLink: (url) => invoke('link_open', { url: String(url ?? '') }),
  });
  Object.defineProperty(window, 'notesApi', { value: api, writable: false, configurable: false });

  // 1b. What the core knows that an interface may show (read-only): the AI's state,
  // the last change an AI made to the UI, and the name the user gave the app.
  // The status bar is built on this.
  //   get() -> { ai: { state, agent, message }, last_ui_change: { summary, time } | null, app_name,
  //              voice: { label } | null,   (voice: the speech-to-text model, for notesApi.transcribe)
  //              speech: { label, voice } | null }   (speech: the read-aloud voice, for notesApi.speak)
  //   onChange(cb) calls cb now and whenever the status changes; returns a stop function.
  //   openCommandBar() opens the AI panel, or closes it if it is open (the status bar's AI item).
  //   onOpenNote(cb) registers what shows a note: the user clicked the name of a note in an answer in the AI
  //     panel, and the app asks the page to open it. cb(id) may return a promise (return false if it could not
  //     show the note); returns a stop function. Register once, when the interface starts. A request that
  //     arrives while the page is still starting is held until it has had a moment to register; a request
  //     nobody takes is shown by the app itself, read-only, over the page.
  // ai.state is one of: unconfigured | idle | starting | ready | busy | error.
  //   usage(refresh = false) -> how big the app is and what it takes to run (Help, App Size and Usage shows the same; an interface can too):
  //     { taken_at_ms, cores, memory: { groups: [{ id, label, bytes, cpu_100ns, processes }], total_bytes } | null,
  //       disk: { rows: [{ id, label, bytes, files, temporary? }], total_bytes, notes } }
  //     memory is the app, its web views and the AI helper program ("app" | "webviews" | "ai"), null where it
  //     can't be read. cpu_100ns is the processor time used so far: take two samples and divide the difference
  //     by (time between them x cores) for a share. The disk part is kept for 30 s unless refresh is true.
  //     Sizes and counts only, never a path. Ask every few seconds at most, and only while the page is visible.
  //
  // "Show this note" comes from the core (`command_bar::note_open`) as a call of __MALLEABLE_OPEN_NOTE__, an
  // id and nothing else, and the answer goes back as a yes or no (`note_open_reply`), so the core can show
  // the note itself when the interface did not take it. The core only listens for that answer while it waits
  // for one.
  // An interface registers once it has started, which for the default one is after its first load of the
  // notes. So a request is held for OPEN_SETTLE_MS after the page's load event (at most OPEN_HOLD_MS if the
  // page has not loaded yet) and then answered no, at once when the page has been up longer than that: an
  // interface that never registers must not make a click wait.
  const OPEN_HOLD_MS = 3000;
  const OPEN_SETTLE_MS = 1500;
  let loadedAt = document.readyState === 'complete' ? Date.now() : 0;
  addEventListener('load', () => (loadedAt = Date.now()), { once: true });
  const openers = new Set();
  let waiting = null; // { id, timer }: asked before anything was registered
  const answerOpen = (handled) => invoke('note_open_reply', { handled }).catch(() => {});
  const deliverOpen = async (id) => {
    let handled = false;
    for (const cb of [...openers]) {
      try {
        if ((await cb(id)) !== false) handled = true;
      } catch (err) {
        rawWarn(`[malleable] opening a note failed: ${fmt(err)}`);
      }
    }
    answerOpen(handled);
  };
  const askToOpen = (id) => {
    id = String(id ?? '');
    if (openers.size) return void deliverOpen(id);
    if (waiting) {
      // An older request nobody took. The core already gave up on it when this one came (and answering
      // for it now would answer this one), so it is just dropped.
      clearTimeout(waiting.timer);
      waiting = null;
    }
    const hold = loadedAt ? Math.max(0, OPEN_SETTLE_MS - (Date.now() - loadedAt)) : OPEN_HOLD_MS;
    if (!hold) return void answerOpen(false);
    waiting = {
      id,
      timer: setTimeout(() => {
        waiting = null;
        answerOpen(false);
      }, hold),
    };
  };
  Object.defineProperty(window, '__MALLEABLE_OPEN_NOTE__', { value: askToOpen, writable: false, configurable: false });

  const appStatus = Object.freeze({
    get: () => invoke('app_status'),
    usage: (refresh = false) => invoke('app_usage', { refresh: !!refresh }),
    onChange(cb) {
      let last = '';
      let stopped = false;
      const tick = async () => {
        if (stopped || document.visibilityState === 'hidden') return;
        try {
          const status = await invoke('app_status');
          const key = JSON.stringify(status);
          if (key !== last) {
            last = key;
            cb(status);
          }
        } catch (_) {}
      };
      const timer = setInterval(tick, 1500);
      tick();
      return () => {
        stopped = true;
        clearInterval(timer);
      };
    },
    // A toggle, unlike Ctrl+K (which opens or focuses). The name is kept: existing UIs call it.
    openCommandBar: () => invoke('command_bar_toggle', { toggle: true }),
    onOpenNote(cb) {
      if (typeof cb !== 'function') throw new TypeError('onOpenNote needs a function');
      openers.add(cb);
      if (waiting) {
        const { id, timer } = waiting;
        clearTimeout(timer);
        waiting = null;
        deliverOpen(id);
      }
      return () => openers.delete(cb);
    },
  });
  Object.defineProperty(window, 'appStatus', { value: appStatus, writable: false, configurable: false });

  // 2. Transient UI state that survives hot reloads (sessionStorage).
  const NS = 'malleable:state:';
  const uiState = Object.freeze({
    get(key, fallback = null) {
      try {
        const raw = sessionStorage.getItem(NS + key);
        return raw === null ? fallback : JSON.parse(raw);
      } catch (_) {
        return fallback;
      }
    },
    set(key, value) {
      try {
        if (value === undefined) sessionStorage.removeItem(NS + key);
        else sessionStorage.setItem(NS + key, JSON.stringify(value));
      } catch (_) {}
    },
  });
  Object.defineProperty(window, 'uiState', { value: uiState, writable: false, configurable: false });

  // Scroll positions of the page and of elements with an id or
  // [data-preserve-scroll] are saved before unload and restored after load.
  const SCROLL_KEY = '__scroll';
  const scrollTargets = () =>
    Array.from(document.querySelectorAll('[data-preserve-scroll], [id]')).filter(
      (el) => el.scrollTop > 0 || el.scrollLeft > 0,
    );
  window.addEventListener('pagehide', () => {
    const saved = { window: [window.scrollX, window.scrollY], elements: {} };
    for (const el of scrollTargets()) {
      const key = el.id ? '#' + el.id : el.getAttribute('data-preserve-scroll');
      if (key) saved.elements[key] = [el.scrollLeft, el.scrollTop];
    }
    uiState.set(SCROLL_KEY, saved);
  });
  const restoreScroll = () => {
    const saved = uiState.get(SCROLL_KEY);
    if (!saved) return;
    window.scrollTo(saved.window[0], saved.window[1]);
    for (const [key, [x, y]] of Object.entries(saved.elements || {})) {
      const el = key.startsWith('#')
        ? document.getElementById(key.slice(1))
        : document.querySelector(`[data-preserve-scroll="${CSS.escape(key)}"]`);
      if (el) {
        el.scrollLeft = x;
        el.scrollTop = y;
      }
    }
  };

  // 3. WebRTC (data channels reach the network around CSP) is taken out by a script of its own,
  // because it has to run in every frame: webview_args::NO_WEBRTC.

  // 4. Error telemetry → runtime_errors.log → MCP tool results.
  let reports = 0;
  const report = (type, detail) => {
    if (reports++ > 200) return;
    invoke('report_ui_error', { payload: `[${type}] ${detail}` }).catch(() => {});
  };
  const short = (url) =>
    String(url || '').replace(/(?:http:\/\/ui\.localhost|ui:\/\/localhost)\//g, '');
  // Keep reports readable for an AI agent: short stacks, compact elements.
  const trimStack = (s) => short(s).split('\n').slice(0, 4).join('\n');
  const describeEl = (el) => {
    const id = el.id ? '#' + el.id : '';
    const cls = el.classList && el.classList.length ? '.' + Array.from(el.classList).slice(0, 3).join('.') : '';
    return `<${el.tagName.toLowerCase()}${id}${cls}>`;
  };
  const fmt = (v) => {
    if (v instanceof Error) return trimStack(v.stack || `${v.name}: ${v.message}`);
    if (typeof Element !== 'undefined' && v instanceof Element) return describeEl(v);
    if (typeof v === 'string') return short(v);
    try {
      return short(JSON.stringify(v));
    } catch (_) {
      return String(v);
    }
  };

  window.addEventListener(
    'error',
    (e) => {
      const t = e.target;
      if (t && t !== window && (t.src || t.href)) {
        report('ResourceError', `failed to load <${t.tagName.toLowerCase()}> ${short(t.src || t.href)}`);
        return;
      }
      const where = e.filename ? ` (${short(e.filename)}:${e.lineno}:${e.colno})` : '';
      const stack = e.error && e.error.stack ? `\n${trimStack(e.error.stack)}` : '';
      report('RuntimeError', `${e.message}${where}${stack}`);
    },
    true,
  );
  window.addEventListener('unhandledrejection', (e) => report('UnhandledPromise', fmt(e.reason)));
  document.addEventListener('securitypolicyviolation', (e) => {
    report(
      'CSPViolation',
      `${e.effectiveDirective} blocked ${e.blockedURI || 'inline'} (the app is offline-only: vendor files locally, no network)`,
    );
  });
  // Tauri's own transport notices are not UI bugs; don't send them to agents.
  const IGNORED = [/^IPC custom protocol failed/];
  for (const level of ['error', 'warn']) {
    const original = console[level].bind(console);
    console[level] = (...args) => {
      original(...args);
      const text = args.map(fmt).join(' ');
      if (IGNORED.some((re) => re.test(text))) return;
      report(level === 'error' ? 'ConsoleError' : 'ConsoleWarn', text);
    };
  }

  // 5. Page-ready signal (used by MCP writes to know the reload finished).
  window.addEventListener('load', () => {
    restoreScroll();
    invoke('ui_ready').catch(() => {});
  });

  // 5b. The AI panel is docked to the window's left edge, full height. The core
  // says how many pixels it covers (--mn-dock; 0 while it is closed) and the page keeps
  // its content out from under it with a left margin on <body>. The last value is cached
  // for the session so a hot reload doesn't jump, then confirmed with the core.
  const DOCK_KEY = 'malleable:dock';
  const whenRoot = (fn) => {
    if (document.documentElement) return fn(document.documentElement);
    new MutationObserver((_, o) => {
      if (document.documentElement) {
        o.disconnect();
        fn(document.documentElement);
      }
    }).observe(document, { childList: true });
  };
  const setDock = (px) => {
    px = Math.max(0, Math.round(Number(px) || 0));
    try {
      sessionStorage.setItem(DOCK_KEY, String(px));
    } catch (_) {}
    whenRoot((html) => html.style.setProperty('--mn-dock', `${px}px`));
  };
  whenRoot((html) => {
    const style = document.createElement('style');
    style.textContent = 'html > body { margin-left: var(--mn-dock, 0px) !important; }';
    html.append(style);
  });
  try {
    setDock(sessionStorage.getItem(DOCK_KEY));
  } catch (_) {
    setDock(0);
  }
  Object.defineProperty(window, '__MALLEABLE_DOCK__', { value: setDock, writable: false, configurable: false });
  const confirmDock = () => invoke('dock_width').then(setDock, () => {});
  confirmDock();
  window.addEventListener('DOMContentLoaded', confirmDock);

  // 5c. The AI panel and the app's own screens take the interface's colours and font. They are
  // the app's own pages, so the theme's values are read here and handed to the core, which keeps
  // only what stays readable (panel_theme.rs). Only the notes page does this: those screens share
  // this web view.
  const THEME_COLOURS = {
    bg: '--bg-primary',
    surface: '--bg-surface',
    hover: '--bg-hover',
    border: '--border',
    text: '--text-primary',
    muted: '--text-muted',
    accent: '--accent',
    onAccent: '--accent-contrast',
    ok: '--ok',
    danger: '--danger',
  };
  let probe = null;
  let pixel = null;
  const readTheme = () => {
    if (!probe?.isConnected) {
      // Invisible, and see-through itself, so a token that isn't there reads as nothing.
      const holder = document.createElement('span');
      probe = document.createElement('span');
      holder.style.cssText = 'display:none !important;color:transparent !important';
      holder.append(probe);
      document.documentElement.append(holder);
    }
    // Painting one pixel turns any way of writing a colour into red, green and blue.
    pixel = pixel || Object.assign(document.createElement('canvas'), { width: 1, height: 1 }).getContext('2d', { willReadFrequently: true });
    const theme = {};
    for (const [key, token] of Object.entries(THEME_COLOURS)) {
      probe.style.cssText = `transition:none !important;color:var(${token}) !important`;
      pixel.clearRect(0, 0, 1, 1);
      pixel.fillStyle = 'transparent';
      pixel.fillStyle = getComputedStyle(probe).color;
      pixel.fillRect(0, 0, 1, 1);
      const [r, g, b, a] = pixel.getImageData(0, 0, 1, 1).data;
      if (a === 255) theme[key] = [r, g, b];
    }
    const font = getComputedStyle(document.documentElement).getPropertyValue('--font-sans').trim();
    if (font) theme.font = font;
    return theme;
  };
  let sentTheme = '';
  const reportTheme = () => {
    if (document.readyState !== 'complete' || document.visibilityState === 'hidden') return;
    let theme;
    try {
      theme = readTheme();
    } catch (_) {
      return;
    }
    const key = JSON.stringify(theme);
    if (key === sentTheme) return;
    sentTheme = key;
    invoke('panel_theme', { theme }).catch(() => {
      sentTheme = '';
    });
  };
  if (location.protocol === 'ui:' || location.hostname === 'ui.localhost') {
    window.addEventListener('load', () => {
      reportTheme();
      new MutationObserver(reportTheme).observe(document.documentElement, {
        attributes: true,
        attributeFilter: ['class', 'data-appearance', 'data-theme'],
      });
      matchMedia('(prefers-color-scheme: dark)').addEventListener('change', reportTheme);
      document.addEventListener('visibilitychange', reportTheme);
      // For a theme changed some other way, such as a stylesheet swapped by the interface.
      setInterval(reportTheme, 2000);
    });
  }

  // 6. Web links. The page can't leave the app, so a click on a link to a web page is handed to
  // the core, which asks the user (on a card of its own) and opens it in their browser. This works
  // for any <a href="https://…"> an interface draws. A link to an attached file asks the same way.
  const follow = (e) => {
    if (!e.isTrusted || (e.type === 'auxclick' && e.button !== 1)) return;
    const link = e.composedPath().find((n) => n instanceof Element && n.matches('a[href], area[href]'));
    // In editable text a plain click places the cursor; Ctrl+click follows the link.
    if (!link || (link.isContentEditable && !(e.ctrlKey || e.metaKey))) return;
    let url;
    try {
      url = new URL(link.getAttribute('href'), document.baseURI);
    } catch (_) {
      return;
    }
    // An attached file, by its reference or its address: the app asks, then opens it outside.
    const attached =
      url.protocol === 'attachment:'
        ? url.pathname
        : url.host === location.host && (/^\/_attachments\/([^/]+)/.exec(url.pathname) || [])[1];
    if (attached) {
      e.preventDefault();
      api.openAttachment(attached).catch((err) => rawWarn(`[malleable] file not opened: ${fmt(err)}`));
      return;
    }
    // Links within the app ("#", a file of the interface) behave as they always did.
    if (!/^https?:$/.test(url.protocol) || url.host === location.host) return;
    e.preventDefault();
    // Not reported to the AI: an address can hold note text.
    api.openLink(url.href).catch((err) => rawWarn(`[malleable] link not opened: ${fmt(err)}`));
  };
  window.addEventListener('click', follow, true);
  window.addEventListener('auxclick', follow, true);

  // 7. Escape-hatch shortcuts, handled before any page listener.
  const parse = (spec) => {
    if (!spec) return null;
    const parts = String(spec).toLowerCase().split('+');
    const key = parts.pop();
    return {
      key,
      mod: parts.some((p) => ['cmdorctrl', 'commandorcontrol', 'ctrl', 'control', 'cmd', 'command', 'super', 'meta'].includes(p)),
      shift: parts.includes('shift'),
      alt: parts.includes('alt') || parts.includes('option'),
    };
  };
  const matches = (e, hk) => {
    if (!hk) return false;
    const key = (e.key || '').toLowerCase();
    const code = (e.code || '').toLowerCase().replace(/^key/, '');
    return (
      (key === hk.key || code === hk.key) &&
      (e.ctrlKey || e.metaKey) === hk.mod &&
      e.shiftKey === hk.shift &&
      e.altKey === hk.alt
    );
  };
  const hk = {
    revert: parse(CONFIG.hotkeys.revert),
    commandBar: parse(CONFIG.hotkeys.command_bar),
    reload: parse(CONFIG.hotkeys.reload),
  };
  const editable = (el) =>
    el && (el.isContentEditable || /^(input|textarea|select)$/i.test(el.tagName));
  window.addEventListener(
    'keydown',
    (e) => {
      let action = null;
      // Inside text fields Ctrl+Shift+Z keeps its usual meaning (redo).
      if (matches(e, hk.revert) && !editable(e.target)) action = 'ui_revert';
      else if (matches(e, hk.commandBar)) action = 'command_bar_toggle';
      else if (matches(e, hk.reload)) action = 'ui_reload';
      if (!action) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      // A held key repeats: one press undoes one change.
      if (action === 'ui_revert' && e.repeat) return;
      invoke(action, action === 'ui_revert' ? { steps: 1 } : {}).catch((err) =>
        rawWarn(`[malleable] ${action} failed: ${fmt(err)}`),
      );
    },
    true,
  );
})();
