// Notes: the note list (sidebar) and the editor. Persistence goes through window.notesApi (SQLite
// via the Rust core); view state goes through window.uiState so it survives reloads. See FEATURES.md.

Features.register({
  id: 'notes',
  slot: 'content',
  css: 'features/notes/notes.css',
  html: `
    <div class="notes" x-data="notesFeature()" @keydown.window="onKey($event)" x-cloak>
      <aside class="sidebar">
        <header class="sidebar-header">
          <label class="search">
            <svg viewBox="0 0 20 20" aria-hidden="true"><circle cx="9" cy="9" r="6"/><path d="m14 14 4 4"/></svg>
            <input type="search" placeholder="Search" x-model="query"
                   @input.debounce.150ms="runSearch()" @keydown.escape="clearSearch()">
          </label>
          <button class="icon-btn" title="New note (Ctrl+N)" @click="createNote()">
            <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M10 4v12M4 10h12"/></svg>
          </button>
        </header>

        <ul class="note-list" id="note-list" @scroll="drawMore($el)">
          <template x-for="note in visibleNotes.slice(0, drawn)" :key="note.id">
            <li class="note-row" :class="{ active: note.id === selectedId }" @click="select(note.id)">
              <div class="row-top">
                <span class="row-title" x-text="displayTitle(note)"></span>
              </div>
              <div class="row-snippet" x-text="snippet(note)"></div>
              <div class="row-date" x-text="relativeTime(note.updated_at)"></div>
            </li>
          </template>
          <li class="list-empty" x-show="visibleNotes.length === 0"
              x-text="query ? 'No matching notes' : 'No notes yet'"></li>
        </ul>
      </aside>

      <main class="editor">
        <template x-if="current">
          <div class="editor-inner" @paste="onPaste($event)" @dragover="onDragOver($event)" @drop="onDrop($event)">
            <div class="toolbar">
              <span class="save-state" :class="attachError ? 'error' : saveState" x-text="attachError || saveLabel()" :title="saveState === 'error' ? saveError : ''"></span>
              <div class="toolbar-actions">
                <button class="ghost" @click="keepSaved().then((ok) => ok && notesApi.showHistory(current.id))">History</button>
                <button class="ghost danger" @click="deleteCurrent()" x-text="confirmDelete ? 'Click again to delete' : 'Delete'"></button>
              </div>
            </div>
            <input class="title-input" placeholder="Untitled" maxlength="2000" x-model="current.title" @input="scheduleSave()">
            <div class="body-input" id="editor-body" data-placeholder="Start writing…"
                 x-init="NoteText($el)" x-effect="current && $el.show(current.id, current.body)"
                 @input="current.body = $el.value; scheduleSave(); countSoon()" @focusout="flushSave()"></div>
            <ul class="attached" x-show="attached().length">
              <template x-for="file in attached()" :key="file.id">
                <li><button :title="file.name" @click="openAttached(file.id)" x-text="file.name"></button></li>
              </template>
            </ul>
          </div>
        </template>
        <template x-if="!current">
          <div class="empty-state">
            <p>Select a note, or press <kbd>Ctrl</kbd> <kbd>N</kbd> to start a new one.</p>
            <button class="primary" @click="createNote()">New note</button>
          </div>
        </template>
      </main>
    </div>`,
});

// How much of each note's text the list holds: the row shows about 90 characters of it, once the
// pictures' references are taken out. The rest is read when the note is opened (select), so that a
// page does not receive every word of every note each time it loads, and it loads after every change
// the AI makes to the app.
const PREVIEW_CHARS = 400;

// The list is newest first. ISO times of one format compare correctly as plain strings, which is far
// quicker than localeCompare (the list is sorted once, when it is loaded, and kept in order after that).
const newestFirst = (a, b) => (a.updated_at < b.updated_at ? 1 : a.updated_at > b.updated_at ? -1 : 0);

// The same words as `text.trim().split(/\s+/).length`, counted without making an array of them: this
// runs on every note the user has open and can be a long text. The numbers from 0xa0 up are the non-ASCII spaces \s knows.
function countWords(text) {
  let words = 0;
  let inWord = false;
  for (let i = 0; i < text.length; i++) {
    const c = text.charCodeAt(i);
    const space =
      c === 32 || (c >= 9 && c <= 13) || c === 0xa0 || c === 0x1680 || (c >= 0x2000 && c <= 0x200a) ||
      c === 0x2028 || c === 0x2029 || c === 0x202f || c === 0x205f || c === 0x3000 || c === 0xfeff;
    if (!space && !inWord) words++;
    inWord = !space;
  }
  return words;
}

function notesFeature() {
  return {
    ...noteAttachments(), // attach.js
    ...noteFormat(), // format.js
    ...noteSaving(), // save.js
    notes: [], // every note, newest first (load, createNote and replace keep it so)
    results: null,
    query: uiState.get('query', ''),
    selectedId: uiState.get('selectedId', null),
    current: null,
    confirmDelete: false,
    drawn: 300, // rows of the list on the page; scrolling down adds more
    words: 0, // of the open note, counted after a pause in typing (countSoon), not at every key
    countTimer: null,

    async init() {
      await this.load();
      if (this.query.trim()) await this.runSearch();
      if (this.selectedId) await this.select(this.selectedId, { restoreCaret: true });
      // The app asks for a note when its name is clicked in an answer in the AI panel. Registered once the
      // list is loaded, so a click made while the page was loading is handled as soon as it is ready.
      appStatus.onOpenNote((id) => this.openFromApp(id));
      this.$watch('query', (v) => uiState.set('query', v));
      // Tell other features (the status bar) how many notes are showing and the open note's stats. Watch
      // the number, not `notes`: a watch on an object reads all of it, every note, at every change.
      for (const key of ['notes.length', 'words', 'current?.id', 'current?.updated_at']) {
        this.$watch(key, () => this.announce());
      }
      this.announce();
      window.addEventListener('pagehide', () => {
        this.saveOnLeaving();
        this.rememberCaret();
      });
    },

    announce() {
      const open = this.current;
      window.dispatchEvent(new CustomEvent('notes:status', {
        detail: {
          count: this.notes.length,
          words: open ? this.words : null, // null = no note open
          edited: open ? open.updated_at : null, // ISO time of the open note's last save
        },
      }));
    },

    async load() {
      // There is no archive here, so a note marked archived (imported, or by an interface that had
      // one) is listed like any other. All of them, a page at a time: oldest first, so that a note
      // made meanwhile does not push another over the edge of a page. Each has only the start of its text.
      const all = [];
      const wanted = { archived: null, order_by: 'created_at', order: 'asc', limit: 1000, body_chars: PREVIEW_CHARS };
      let page;
      do {
        page = await notesApi.list({ ...wanted, offset: all.length });
        all.push(...page);
      } while (page.length === wanted.limit);
      this.notes = all.sort(newestFirst);
    },

    // Thousands of rows on the page at once would make it stall at every save.
    drawMore(list) {
      const nearEnd = list.scrollTop + list.clientHeight > list.scrollHeight - 1000;
      if (nearEnd && this.drawn < this.visibleNotes.length) this.drawn += 300;
    },

    // A getter runs at every access and Alpine doesn't keep its result, so this must stay cheap: `notes`
    // is already in order, and sorting it here would sort every note every time a row is drawn.
    get visibleNotes() {
      return this.results || this.notes;
    },

    // Count the open note's words in a moment, not now: at most a few times a second while typing.
    countSoon() {
      if (this.countTimer) return;
      this.countTimer = setTimeout(() => {
        this.countTimer = null;
        this.words = countWords(this.current?.body || '');
      }, 300);
    },

    async runSearch() {
      const q = this.query.trim();
      if (!q) return (this.results = null);
      // There is no archive here, so a note marked archived is found like any other.
      this.results = await notesApi.search(q, { include_archived: true, body_chars: PREVIEW_CHARS });
    },

    clearSearch() {
      this.query = '';
      this.results = null;
    },

    deselect() {
      this.current = null;
      this.selectedId = null;
      uiState.set('selectedId', null);
    },

    async select(id, { restoreCaret = false } = {}) {
      // Already open: the editor holds the newest text, which the list may not have yet.
      if (this.current?.id === id) return;
      if (!(await this.keepSaved())) return;
      // The list holds only the start of each text, so the note is read whole.
      const note = await notesApi.get(id);
      if (!note) return this.deselect();
      this.selectedId = id;
      uiState.set('selectedId', id);
      this.current = { ...note };
      this.words = countWords(note.body);
      this.nothingToSave();
      this.confirmDelete = false;
      if (restoreCaret) this.$nextTick(() => this.restoreCaret());
    },

    // Show the note the app asks for (appStatus.onOpenNote), even if the search or the scroll position hides its row.
    async openFromApp(id) {
      this.clearSearch();
      await this.select(id);
      const at = this.visibleNotes.findIndex((n) => n.id === id);
      if (at >= this.drawn) this.drawn = at + 1;
      this.$nextTick(() => document.querySelector('.note-row.active')?.scrollIntoView({ block: 'nearest' }));
    },

    async createNote() {
      if (!(await this.keepSaved())) return;
      this.clearSearch();
      const note = await notesApi.upsert({ kind: 'note', title: '', body: '' });
      this.notes.unshift(note);
      await this.select(note.id);
      this.$nextTick(() => document.querySelector('.title-input')?.focus());
    },

    // A note was saved: put it in the list in its place (newest first). The list holds only the start of each
    // text, as it came from the app, so a whole text is cut to that here and not carried around.
    replace(saved) {
      const item = saved.body.length > PREVIEW_CHARS
        ? { ...saved, body: saved.body.slice(0, PREVIEW_CHARS), body_truncated: true }
        : saved;
      const i = this.notes.findIndex((n) => n.id === item.id);
      if (i >= 0) this.notes.splice(i, 1);
      const at = this.notes.findIndex((n) => n.updated_at <= item.updated_at); // usually the first row
      this.notes.splice(at < 0 ? this.notes.length : at, 0, item);
      if (this.results) {
        const j = this.results.findIndex((n) => n.id === item.id);
        if (j >= 0) this.results.splice(j, 1, item);
      }
    },

    async deleteCurrent() {
      if (!this.confirmDelete) {
        this.confirmDelete = true;
        setTimeout(() => (this.confirmDelete = false), 3000);
        return;
      }
      const id = this.current.id;
      await this.flushSave(); // so the Trash gets the newest text, and no save arrives after it
      clearTimeout(this.saveTimer);
      await notesApi.remove(id);
      this.notes = this.notes.filter((n) => n.id !== id);
      if (this.results) this.results = this.results.filter((n) => n.id !== id);
      this.deselect();
    },

    onKey(e) {
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.key.toLowerCase() === 'n') {
        e.preventDefault();
        this.createNote();
      }
    },

    rememberCaret() {
      const el = document.getElementById('editor-body');
      if (!el) return;
      uiState.set('caret', {
        id: this.selectedId,
        start: el.selectionStart,
        end: el.selectionEnd,
        scroll: el.scrollTop,
        focused: el.contains(document.activeElement),
      });
    },

    restoreCaret() {
      const caret = uiState.get('caret');
      const el = document.getElementById('editor-body');
      if (!caret || !el || caret.id !== this.selectedId) return;
      el.scrollTop = caret.scroll || 0;
      if (caret.focused) {
        el.focus();
        el.setSelectionRange(caret.start, caret.end);
      }
    },
  };
}
