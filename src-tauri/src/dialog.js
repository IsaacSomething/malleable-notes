// The Help menu's small dialogs (Keyboard Shortcuts, About), drawn over the page. The core runs this
// script in the main window's page when a menu item is chosen, with what to show filled in
// (dialogs.rs), so it works on every platform and over any page: the notes, the setup screens, the
// recovery page. It lives in a closed shadow root, starts below the title bar so the window buttons
// keep working, stays clear of the docked AI panel, and takes its colours from the page. It only
// shows text: it has no access to anything.
(() => {
  const SPEC = /*__DIALOG__*/ {}; // { name, title, lead?, sections: [{ title?, rows?, note? }] }
  const TAG = 'mn-dialog';
  const html = document.documentElement;
  const showing = document.querySelector(TAG);
  if (!html || showing?.dataset.name === SPEC.name) return; // no page yet, or this one is already up
  showing?.mnClose?.(); // one dialog at a time

  const CSS = `
    :host { --muted: color-mix(in srgb, var(--fg) 62%, var(--bg)); --line: color-mix(in srgb, var(--fg) 15%, var(--bg)); }
    * { box-sizing: border-box; }
    .scrim { position: absolute; inset: 0; display: flex; overflow: auto; padding: 24px; background: rgba(0, 0, 0, 0.45);
             color: var(--fg); font: 13px/1.45 system-ui, "Segoe UI", sans-serif; -webkit-font-smoothing: antialiased; user-select: none; }
    .card { width: min(480px, 100%); margin: auto; padding: 22px 24px 18px; background: var(--bg); border: 1px solid var(--line);
            border-radius: 8px; box-shadow: 0 16px 48px rgba(0, 0, 0, 0.35); outline: 0; }
    h2 { margin: 0 0 2px; font-size: 16px; font-weight: 600; }
    h3 { margin: 20px 0 6px; font: 500 11px ui-monospace, Consolas, monospace; letter-spacing: 0.08em; text-transform: uppercase; color: var(--muted); }
    .lead { margin: 6px 0 0; }
    .lead + .row { margin-top: 16px; }
    .row { display: flex; align-items: baseline; justify-content: space-between; gap: 20px; padding: 7px 0; border-top: 1px solid var(--line); }
    .value { flex: none; font: 12.5px ui-monospace, Consolas, monospace; white-space: nowrap; }
    .note { margin: 8px 0 0; color: var(--muted); font-size: 12.5px; }
    .actions { display: flex; justify-content: flex-end; margin-top: 20px; }
    button { padding: 6px 18px; border: 1px solid var(--line); border-radius: 5px; background: color-mix(in srgb, var(--fg) 6%, var(--bg));
             color: inherit; font: inherit; cursor: default; }
    button:hover { background: color-mix(in srgb, var(--fg) 12%, var(--bg)); }
    button:focus-visible { outline: 2px solid var(--fg); outline-offset: 2px; }`;

  // What the dialog looks like when the page gives no colours: the core palette (same values as
  // shell/appearance.css).
  const CORE = { light: ['#ffffff', '#1b1b1d'], dark: ['#2b2b2b', '#e8e8e8'], reading: ['#f5f0e6', '#3a3126'] };
  const opaque = (c) => !!c && c !== 'transparent' && !/,\s*0\)$/.test(c);

  const el = (tag, cls, text) => {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  };

  const look = html.dataset.appearance || (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light');
  const [coreBg, coreFg] = CORE[look] || CORE.light;
  const rootStyle = getComputedStyle(html);
  const bodyStyle = document.body ? getComputedStyle(document.body) : null;
  const bg = opaque(bodyStyle?.backgroundColor) ? bodyStyle.backgroundColor : opaque(rootStyle.backgroundColor) ? rootStyle.backgroundColor : coreBg;
  const fg = (bodyStyle || rootStyle).color || coreFg;

  // Below the in-window title bar (Windows), whose window buttons must stay usable; and right of the
  // AI panel, which is a native view that always draws above the page (--mn-dock is how many
  // pixels it covers, kept up to date by bootstrap.js).
  const bar = document.querySelector('mn-titlebar');
  const top = bar ? Math.round(bar.getBoundingClientRect().bottom) : 0;

  const host = document.createElement(TAG);
  host.dataset.name = SPEC.name;
  host.setAttribute('role', 'dialog');
  host.setAttribute('aria-modal', 'true');
  host.setAttribute('aria-label', SPEC.title);
  // Just under the title bar's own layer, so that bar's menus still open above the dialog.
  host.style.cssText = `all: initial !important; display: block !important; position: fixed !important; z-index: 2147483646 !important; top: ${top}px !important; right: 0 !important; bottom: 0 !important; left: var(--mn-dock, 0px) !important;`;
  host.style.setProperty('--bg', bg);
  host.style.setProperty('--fg', fg);
  const root = host.attachShadow({ mode: 'closed' });
  root.append(el('style', '', CSS));

  const scrim = el('div', 'scrim');
  const card = el('div', 'card');
  card.append(el('h2', '', SPEC.title));
  if (SPEC.lead) card.append(el('p', 'lead', SPEC.lead));
  for (const section of SPEC.sections) {
    if (section.title) card.append(el('h3', '', section.title));
    for (const row of section.rows || []) {
      const line = el('div', 'row');
      line.append(el('span', 'what', row.what), el('span', 'value', row.value));
      card.append(line);
    }
    if (section.note) card.append(el('p', 'note', section.note));
  }
  const closeButton = el('button', '', 'Close');
  closeButton.type = 'button';
  const actions = el('div', 'actions');
  actions.append(closeButton);
  card.append(actions);
  scrim.append(card);
  root.append(scrim);

  const before = document.activeElement;
  function close() {
    document.removeEventListener('keydown', onKey, true);
    host.remove();
    if (before && before !== document.body && before.isConnected) before.focus?.(); // back where the user was typing
  }
  function onKey(e) {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopImmediatePropagation();
      close();
    } else if (e.key === 'Tab') {
      e.preventDefault(); // the only thing to reach is the Close button
      closeButton.focus();
    }
  }
  closeButton.addEventListener('click', close);
  scrim.addEventListener('mousedown', (e) => e.target === scrim && close()); // a click on the dimmed part
  document.addEventListener('keydown', onKey, true);
  host.mnClose = close;

  html.append(host);
  closeButton.focus({ preventScroll: true }); // in a small window, start at the top
})();
