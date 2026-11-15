// Tiny feature registry. A feature is a folder features/<id>/ whose script
// calls Features.register(...) to put its markup into one of the page's slots.
//
//   Features.register({
//     id: 'notes',                        // unique; same as the folder name
//     slot: 'content',                    // 'header' | 'content' | 'footer' | 'overlay'
//     css: 'features/notes/notes.css',    // optional: a path or an array of paths
//     html: `<div x-data="notesFeature()">…</div>`,
//   });
//
// Slots: header = a bar across the top (empty until a feature fills it),
// content = the main area, footer = a slim bar along the bottom edge (the status
// bar lives there), overlay = floating panels and dialogs above all.
// The script that calls register() must be listed in index.html before Alpine.
(() => {
  const SLOTS = ['header', 'content', 'footer', 'overlay'];
  const registered = [];

  function register({ id, slot = 'content', html = '', css = [] }) {
    if (!/^[a-z][a-z0-9-]*$/.test(id || '')) {
      throw new Error(`Features.register: bad id ${JSON.stringify(id)} (lowercase letters, digits and -)`);
    }
    if (registered.includes(id)) throw new Error(`Features.register: "${id}" is registered twice`);
    const host = document.getElementById(`slot-${slot}`);
    if (!host) throw new Error(`Features.register("${id}"): unknown slot "${slot}" (use ${SLOTS.join(', ')})`);

    const root = document.createElement('section');
    root.dataset.feature = id;
    root.innerHTML = html;

    // Keep the feature invisible until its stylesheets arrive, so a reload
    // never flashes unstyled markup.
    const loading = [].concat(css).map(
      (href) =>
        new Promise((done) => {
          const link = document.createElement('link');
          link.rel = 'stylesheet';
          link.href = href;
          link.onload = link.onerror = done; // a failure is reported by the app's error capture
          document.head.append(link);
        }),
    );
    if (loading.length) {
      root.style.visibility = 'hidden';
      Promise.all(loading).then(() => {
        root.style.visibility = '';
      });
    }

    host.append(root);
    registered.push(id);
  }

  Object.defineProperty(window, 'Features', {
    value: Object.freeze({ register, list: () => [...registered] }),
    writable: false,
    configurable: false,
  });
})();
