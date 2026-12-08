// In-window title bar (Windows). One slim row: the logo, the File / UI / AI / Help menus, a
// drag area and the window buttons. The core injects this script into every page the
// main window shows (the AI-written UI, setup, recovery), so the menus exist even
// when the UI is blank or broken. It lives in a closed shadow root, reserves its own
// space at the top of the page, and takes its colours from the page so it blends in.
// If it cannot be built, the window gets its native frame back so it is never a trap.
(() => {
  if (window.__MALLEABLE_TITLEBAR__) return;
  Object.defineProperty(window, '__MALLEABLE_TITLEBAR__', { value: true });

  const CONFIG = /*__MALLEABLE_TITLEBAR__*/ { hotkeys: {} };
  const HEIGHT = 32;
  let internals = null;
  const invoke = (cmd, args) => {
    internals = internals || window.__TAURI_INTERNALS__;
    return internals.invoke(cmd, args);
  };
  const nativeFrame = () => invoke('window_control', { action: 'native_frame' }).catch(() => {});

  // What the user calls the app. The core owns it (the user names the app during setup);
  // it is asked for on every page and again whenever setup says it may have changed. It
  // starts empty so a renamed app never flashes its old name.
  const DEFAULT_NAME = 'Malleable Notes';
  let appName = '';
  let nameLabel = null;
  const showName = (name) => {
    appName = name;
    if (nameLabel) nameLabel.textContent = name;
  };
  const refreshName = () =>
    invoke('app_status').then(
      (status) => showName(typeof status?.app_name === 'string' && status.app_name ? status.app_name : DEFAULT_NAME),
      () => showName(DEFAULT_NAME),
    );

  // ------------------------------------------------------------ menus
  const hk = CONFIG.hotkeys || {};
  const MENUS = [
    {
      label: 'File',
      key: 'f',
      items: [
        { id: 'file.open_ui', label: 'Open UI Folder' },
        { id: 'file.open_data', label: 'Open Data Folder' },
        { id: 'file.export', label: 'Export Notes' },
        { id: 'file.import', label: 'Import Notes…' },
        { id: 'file.backups', label: 'Restore a Backup…' },
        { id: 'file.history', label: 'Note History…' },
        { id: 'file.trash', label: 'Trash…' },
        '-',
        { id: 'file.start_over', label: 'Start Over…' },
        { id: 'file.quit', label: 'Quit' },
      ],
    },
    {
      label: 'UI',
      key: 'u',
      items: [
        { id: 'ui.revert', label: 'Revert Last UI Change', hotkey: hk.revert },
        { label: 'Restore Version', versions: true },
        { id: 'ui.reset', label: 'Reset to Default UI…' },
        { id: 'ui.tidy', label: 'Tidy Up UI…' },
        '-',
        { label: 'Theme', themes: true },
        { id: 'ui.libraries', label: 'Libraries…' },
        { id: 'ui.reload', label: 'Reload UI', hotkey: hk.reload },
        { id: 'ui.devtools', label: 'Developer Tools' },
      ],
    },
    {
      label: 'AI',
      key: 'a',
      items: [
        { id: 'ai.command_bar', label: 'AI Panel', hotkey: hk.command_bar },
        { id: 'ai.setup', label: 'Set Up AI…' },
        '-',
        { id: 'ai.copy_claude', label: 'Copy Claude Code Setup Command' },
        { id: 'ai.copy_json', label: 'Copy MCP Config (JSON)' },
        { id: 'ai.http', label: 'HTTP Endpoint and Token…' },
      ],
    },
    {
      label: 'Help',
      key: 'h',
      items: [
        { id: 'help.welcome', label: 'Welcome Tour…' },
        { id: 'help.ollama', label: 'Set Up Ollama…' },
        { id: 'help.shortcuts', label: 'Keyboard Shortcuts…' },
        { id: 'help.usage', label: 'App Size and Usage…' },
        { id: 'help.ideas', label: 'Ideas to Build…' },
        '-',
        { id: 'help.about', get label() { return `About ${appName || DEFAULT_NAME}`; } },
      ],
    },
  ];
  const niceKey = (spec) => String(spec || '').replace(/CmdOrCtrl|CommandOrControl/gi, 'Ctrl');
  // The UI menu's Theme item: the three themes, then "follow the system". The ids are the names
  // the core knows (appearance.rs, Appearance::ALL); choosing one runs the menu action `ui.theme:<id>`.
  const THEMES = [['light', 'Light'], ['dark', 'Dark'], ['reading', 'Reading'], ['system', 'Follow System']];

  // ------------------------------------------------------------ look
  const LAYOUT = `
    html { display: flex !important; flex-direction: column !important; height: 100% !important; overflow: hidden !important; }
    html > body { flex: 1 1 0 !important; min-height: 0 !important; height: auto !important; overflow: auto !important; }`;

  const CSS = `
    :host { --muted: color-mix(in srgb, var(--fg) 62%, var(--bg)); --hover: color-mix(in srgb, var(--fg) 10%, var(--bg));
            --line: color-mix(in srgb, var(--fg) 15%, var(--bg)); --raised: color-mix(in srgb, var(--fg) 5%, var(--bg)); }
    * { box-sizing: border-box; }
    .bar { display: flex; align-items: stretch; height: ${HEIGHT}px; background: var(--bg); color: var(--fg); border-bottom: 1px solid var(--line);
           font: 12.5px/1 system-ui, "Segoe UI", sans-serif; user-select: none; -webkit-font-smoothing: antialiased; }
    /* The AI panel is a native view that always draws above the page, and it runs the full
       height of the window, so it covers the left end of this bar and a dropdown over it
       would be hidden. While the panel is open the logo and menus start just past its edge
       instead: --mn-dock is how many pixels it covers (0 when closed), set on <html> by
       bootstrap.js and updated on every frame of its slide, so they move with it. */
    .logo { display: grid; place-items: center; width: 40px; color: var(--fg); margin-left: var(--mn-dock, 0px); }
    .logo svg { width: 16px; height: 16px; fill: none; stroke: currentColor; stroke-width: 1.4; stroke-linecap: round; stroke-linejoin: round; }
    .menus { display: flex; align-items: center; gap: 2px; }
    .top { height: 24px; padding: 0 10px; border: 0; border-radius: 4px; background: none; color: inherit; font: inherit; cursor: default; }
    .top:hover, .top.on { background: var(--hover); }
    .drag { flex: 1; min-width: 40px; display: flex; align-items: center; justify-content: center; color: var(--muted); }
    .win { display: flex; }
    .wb { display: grid; place-items: center; width: 46px; border: 0; background: none; color: inherit; cursor: default; }
    .wb:hover { background: var(--hover); }
    .wb.close:hover { background: #c42b1c; color: #fff; }
    .wb svg { width: 11px; height: 11px; fill: none; stroke: currentColor; stroke-width: 1; }
    .wb .restore { display: none; }
    .max .wb .restore { display: block; }
    .max .wb .square { display: none; }
    .menu { position: absolute; top: ${HEIGHT}px; z-index: 1; min-width: 250px; padding: 4px; background: var(--bg); color: var(--fg); border: 1px solid var(--line);
            font: 12.5px/1 system-ui, "Segoe UI", sans-serif; user-select: none; -webkit-font-smoothing: antialiased;
            border-radius: 6px; box-shadow: 0 10px 28px rgba(0, 0, 0, 0.28); }
    .menu[hidden] { display: none; }
    .item { position: relative; display: flex; align-items: center; justify-content: space-between; gap: 28px; height: 28px; padding: 0 10px; border-radius: 4px; cursor: default; white-space: nowrap; outline: 0; }
    .item:hover, .item:focus, .item.open { background: var(--hover); }
    .item.off { color: var(--muted); pointer-events: none; }
    .item .label { overflow: hidden; text-overflow: ellipsis; line-height: 1.5; }
    .item .key { color: var(--muted); font-size: 12px; }
    .item.has-sub::after { content: ""; width: 5px; height: 5px; border: solid var(--muted); border-width: 1.2px 1.2px 0 0; transform: rotate(45deg); margin-left: -12px; }
    .sep { height: 1px; margin: 4px 6px; background: var(--line); }
    .sub { display: none; position: absolute; left: calc(100% + 4px); top: -5px; min-width: 330px; max-width: 460px; padding: 4px; background: var(--bg);
           border: 1px solid var(--line); border-radius: 6px; box-shadow: 0 10px 28px rgba(0, 0, 0, 0.28); }
    .has-sub:hover > .sub, .has-sub.open > .sub { display: block; }
    .sub.small { min-width: 200px; }
    .sub .id { color: var(--muted); font: 11.5px ui-monospace, Consolas, monospace; margin-right: 10px; }
    .sub .empty { padding: 6px 10px; color: var(--muted); }
    @media (prefers-reduced-motion: no-preference) { .menu { animation: pop 0.08s ease-out; } @keyframes pop { from { opacity: 0; transform: translateY(-2px); } } }`;

  // What the bar looks like when the page gives no colours: the core palette (same
  // values as shell/appearance.css).
  const CORE = { light: ['#ffffff', '#1b1b1d'], dark: ['#2b2b2b', '#e8e8e8'], reading: ['#f5f0e6', '#3a3126'] };
  const opaque = (c) => !!c && c !== 'transparent' && !/,\s*0\)$/.test(c);

  const svg = (inner, cls) => `<svg viewBox="0 0 16 16" aria-hidden="true"${cls ? ` class="${cls}"` : ''}>${inner}</svg>`;
  const LOGO = svg('<path d="M4 1.8h5.6L12.2 4.4v9.8H4z"/><path d="M6.2 7.2h4M6.2 9.4h4M6.2 11.6h2.4"/>');
  const ICON = {
    min: '<svg viewBox="0 0 10 10"><path d="M0 5.5h10"/></svg>',
    max: '<svg viewBox="0 0 10 10"><rect class="square" x="0.5" y="0.5" width="9" height="9"/><g class="restore"><path d="M2.5 2.5v-2h7v7h-2"/><rect x="0.5" y="2.5" width="7" height="7"/></g></svg>',
    close: '<svg viewBox="0 0 10 10"><path d="M0 0l10 10M10 0L0 10"/></svg>',
  };

  const el = (tag, cls, html) => {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (html != null) e.innerHTML = html;
    return e;
  };
  const text = (tag, cls, value) => {
    const e = el(tag, cls);
    e.textContent = value;
    return e;
  };

  // ------------------------------------------------------------ build
  let host;
  let root;
  let bar;
  let panel;
  let openIndex = -1;
  let versions = [];

  function build() {
    host = document.createElement('mn-titlebar');
    host.style.cssText = `all: initial !important; display: block !important; flex: none !important; position: relative !important; z-index: 2147483647 !important; height: ${HEIGHT + 1}px !important;`;
    root = host.attachShadow({ mode: 'closed' });
    root.append(text('style', '', CSS));

    bar = el('div', 'bar');
    bar.setAttribute('role', 'menubar');
    bar.append(el('div', 'logo', LOGO));
    const menus = el('nav', 'menus');
    MENUS.forEach((m, i) => {
      const b = text('button', 'top', m.label);
      b.setAttribute('aria-haspopup', 'true');
      b.addEventListener('mousedown', (e) => e.preventDefault());
      b.addEventListener('click', () => (openIndex === i ? close() : openMenu(i)));
      b.addEventListener('mouseenter', () => openIndex >= 0 && openIndex !== i && openMenu(i));
      menus.append(b);
    });
    bar.append(menus);

    const drag = text('div', 'drag', appName);
    nameLabel = drag;
    drag.addEventListener('mousedown', (e) => {
      if (e.button !== 0) return;
      invoke('window_control', { action: e.detail === 2 ? 'toggle_maximize' : 'drag' }).then(setMaximized, () => {});
    });
    bar.append(drag);

    const win = el('div', 'win');
    for (const [action, cls, icon, label] of [['minimize', 'min', ICON.min, 'Minimize'], ['toggle_maximize', 'maxbtn', ICON.max, 'Maximize'], ['close', 'close', ICON.close, 'Close']]) {
      const b = el('button', `wb ${cls}`, icon);
      b.title = label;
      b.setAttribute('aria-label', label);
      b.addEventListener('click', () => invoke('window_control', { action }).then(setMaximized, () => {}));
      win.append(b);
    }
    bar.append(win);

    panel = el('div', 'menu');
    panel.hidden = true;
    panel.setAttribute('role', 'menu');
    root.append(bar, panel);
  }

  function setMaximized(maximized) {
    if (typeof maximized === 'boolean') bar.classList.toggle('max', maximized);
  }

  function openMenu(i, focusFirst = false) {
    openIndex = i;
    const m = MENUS[i];
    [...bar.querySelectorAll('.top')].forEach((b, n) => b.classList.toggle('on', n === i));
    panel.replaceChildren();
    for (const entry of m.items) {
      if (entry === '-') {
        panel.append(el('div', 'sep'));
        continue;
      }
      const row = el('div', 'item');
      row.tabIndex = -1;
      row.setAttribute('role', 'menuitem');
      row.append(text('span', 'label', entry.label));
      if (entry.hotkey) row.append(text('span', 'key', niceKey(entry.hotkey)));
      if (entry.versions) {
        row.classList.add('has-sub');
        row.append(versionList());
      } else if (entry.themes) {
        row.classList.add('has-sub');
        row.append(themeList());
      } else {
        row.addEventListener('click', () => run(entry.id));
      }
      panel.append(row);
    }
    panel.style.left = `${bar.querySelectorAll('.top')[i].offsetLeft}px`;
    panel.hidden = false;
    if (m.items.some((e) => e.versions)) loadVersions();
    if (focusFirst) panel.querySelector('.item')?.focus();
  }

  function close() {
    openIndex = -1;
    panel.hidden = true;
    bar.querySelectorAll('.top').forEach((b) => b.classList.remove('on'));
  }

  function run(id) {
    close();
    invoke('menu_action', { id }).catch((e) => console.warn(`[titlebar] ${id} failed:`, e));
  }

  // "Theme": the theme in use is marked and can't be picked again. It is read from the page's
  // data-appearance attribute, which the core keeps in step (no attribute means "follow the system").
  function themeList() {
    const sub = el('div', 'sub small');
    sub.setAttribute('role', 'menu');
    const now = document.documentElement.dataset.appearance || 'system';
    for (const [id, label] of THEMES) {
      const current = id === now;
      const row = el('div', current ? 'item off' : 'item');
      row.tabIndex = -1;
      row.setAttribute('role', 'menuitem');
      row.append(text('span', 'label', label));
      if (current) row.append(text('span', 'key', 'current'));
      else row.addEventListener('click', (e) => (e.stopPropagation(), run(`ui.theme:${id}`)));
      sub.append(row);
    }
    return sub;
  }

  // "Restore Version": the recent versions of the UI, newest first (the first is the current one).
  function versionList() {
    const sub = el('div', 'sub');
    sub.setAttribute('role', 'menu');
    fillVersions(sub);
    return sub;
  }

  function fillVersions(sub) {
    sub.replaceChildren();
    if (!versions.length) sub.append(text('div', 'empty', 'No versions yet'));
    versions.forEach((v, n) => {
      const row = el('div', n === 0 ? 'item off' : 'item');
      row.tabIndex = -1;
      row.setAttribute('role', 'menuitem');
      row.append(text('span', 'label', ''));
      const label = row.firstChild;
      label.append(text('span', 'id', v.short_id), document.createTextNode(`${v.summary.replace(/^\[[a-z]+\]\s*/, '')}${n === 0 ? '   (current)' : ''}`));
      if (n > 0) row.addEventListener('click', (e) => (e.stopPropagation(), run(`ui.restore:${v.id}`)));
      sub.append(row);
    });
    // The menu lists only the newest few; every version is on the "All changes" screen
    // (the core's menu_action 'ui.history_all', see menu::ALL_CHANGES_ID).
    sub.append(el('div', 'sep'));
    const all = el('div', 'item');
    all.tabIndex = -1;
    all.setAttribute('role', 'menuitem');
    all.append(text('span', 'label', 'View All Changes…'));
    all.addEventListener('click', (e) => (e.stopPropagation(), run('ui.history_all')));
    sub.append(all);
  }

  async function loadVersions() {
    try {
      versions = await invoke('ui_history');
    } catch (_) {
      versions = [];
    }
    const sub = panel.querySelector('.sub');
    if (sub) fillVersions(sub);
  }

  // ------------------------------------------------------------ keyboard and focus
  function onKey(e) {
    // Alt+F / Alt+U / Alt+A / Alt+H open a menu; Alt on its own focuses the first one.
    if (e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey) {
      const i = MENUS.findIndex((m) => m.key === e.key.toLowerCase());
      if (i >= 0) {
        e.preventDefault();
        e.stopImmediatePropagation();
        openMenu(i, true);
        return;
      }
    }
    if (e.key === 'Alt') {
      altAlone = !e.repeat;
      return;
    }
    altAlone = false;
    if (openIndex < 0) return;
    // The arrow keys move within the list the focus is in: a submenu, or the menu itself.
    const active = root.activeElement;
    const sub = active?.closest('.sub');
    const items = [...(sub || panel).querySelectorAll(':scope > .item:not(.off)')];
    const at = items.indexOf(active);
    const go = (n) => items[(n + items.length) % items.length]?.focus();
    const stop = () => (e.preventDefault(), e.stopImmediatePropagation());
    // Back from a submenu to the row that opened it (which is then the only one open).
    const leaveSub = () => {
      const parent = sub.closest('.has-sub');
      parent.classList.remove('open');
      parent.focus();
    };
    if (e.key === 'Escape') (stop(), sub ? leaveSub() : close());
    else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      stop();
      go(e.key === 'ArrowDown' ? at + 1 : at < 0 ? -1 : at - 1);
      // Moving on in the menu itself puts away a submenu that was opened with the keyboard.
      if (!sub) panel.querySelectorAll('.has-sub.open').forEach((row) => row !== root.activeElement && row.classList.remove('open'));
    } else if (e.key === 'ArrowRight' && !sub && active?.classList.contains('has-sub')) {
      stop();
      active.classList.add('open');
      active.querySelector('.item:not(.off)')?.focus();
    } else if (e.key === 'ArrowRight' && !sub) (stop(), openMenu((openIndex + 1) % MENUS.length, true));
    else if (e.key === 'ArrowLeft' && sub) (stop(), leaveSub());
    else if (e.key === 'ArrowLeft') (stop(), openMenu((openIndex + MENUS.length - 1) % MENUS.length, true));
    else if (e.key === 'Enter' || e.key === ' ') {
      stop();
      root.activeElement?.click();
    }
  }
  let altAlone = false;

  // ------------------------------------------------------------ colours
  function sync() {
    if (!host?.isConnected) return;
    const html = document.documentElement;
    const body = document.body;
    const look = html.dataset.appearance || (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light');
    const [coreBg, coreFg] = CORE[look] || CORE.light;
    const rootStyle = getComputedStyle(html);
    const bodyStyle = body ? getComputedStyle(body) : null;
    const bg = opaque(bodyStyle?.backgroundColor) ? bodyStyle.backgroundColor : opaque(rootStyle.backgroundColor) ? rootStyle.backgroundColor : coreBg;
    const fg = (bodyStyle || rootStyle).color || coreFg;
    host.style.setProperty('--bg', bg);
    host.style.setProperty('--fg', fg);
  }

  // ------------------------------------------------------------ start
  function mount() {
    try {
      const html = document.documentElement;
      html.setAttribute('data-titlebar', ''); // pages may hide their own title text: the bar already shows it
      html.append(text('style', '', LAYOUT));
      build();
      html.prepend(host);
      sync();

      new MutationObserver(sync).observe(html, { attributes: true, attributeFilter: ['class', 'style', 'data-appearance', 'data-theme'] });
      document.addEventListener('DOMContentLoaded', () => {
        sync();
        // The page now scrolls inside <body>, so keep that scroll position across reloads.
        document.body?.setAttribute('data-preserve-scroll', '__body');
        if (document.body) new MutationObserver(sync).observe(document.body, { attributes: true, attributeFilter: ['class', 'style'] });
      });
      window.addEventListener('load', () => {
        sync();
        if (!host.isConnected) document.documentElement.prepend(host); // something removed it: put it back
        if (!host.isConnected) nativeFrame();
      });
      document.addEventListener('visibilitychange', sync);
      matchMedia('(prefers-color-scheme: dark)').addEventListener('change', sync);
      setInterval(() => document.visibilityState === 'visible' && sync(), 2000);

      document.addEventListener('keydown', onKey, true);
      document.addEventListener('keyup', (e) => {
        if (e.key === 'Alt' && altAlone) openIndex >= 0 ? close() : openMenu(0, true);
        altAlone = false;
      }, true);
      document.addEventListener('mousedown', (e) => openIndex >= 0 && !e.composedPath().includes(host) && close(), true);
      window.addEventListener('blur', close);
      let timer;
      window.addEventListener('resize', () => {
        clearTimeout(timer);
        timer = setTimeout(() => invoke('window_control', { action: 'is_maximized' }).then(setMaximized, () => {}), 120);
      });
      invoke('window_control', { action: 'is_maximized' }).then(setMaximized, () => {});
      refreshName();
      // The setup pages fire this after saving a name. The page only says "look again": the
      // name shown is always the one the core reports, so a page cannot put its own text here.
      window.addEventListener('malleable:app-name', refreshName);
    } catch (err) {
      console.warn('[titlebar] could not start; restoring the native frame:', err);
      nativeFrame();
    }
  }

  if (document.documentElement) mount();
  else {
    new MutationObserver((_, o) => {
      if (document.documentElement) {
        o.disconnect();
        mount();
      }
    }).observe(document, { childList: true });
  }
})();
