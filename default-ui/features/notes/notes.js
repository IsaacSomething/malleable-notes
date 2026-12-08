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

        <nav class="tabs">
          <button :class="{ on: !showArchived }" @click="setArchived(false)">Notes</button>
          <button :class="{ on: showArchived }" @click="setArchived(true)">Archive</button>
        </nav>

        <ul class="note-list" id="note-list">
          <template x-for="note in visibleNotes" :key="note.id">
            <li class="note-row" :class="{ active: note.id === selectedId }" @click="select(note.id)">
              <div class="row-top">
                <span class="row-title" x-text="displayTitle(note)"></span>
                <span class="pin" x-show="note.pinned" title="Pinned"></span>
              </div>
              <div class="row-snippet" x-text="snippet(note)"></div>
              <div class="row-date" x-text="relativeTime(note.updated_at)"></div>
            </li>
          </template>
          <li class="list-empty" x-show="visibleNotes.length === 0"
              x-text="query ? 'No matching notes' : (showArchived ? 'Nothing archived' : 'No notes yet')"></li>
        </ul>
      </aside>

      <main class="editor">
        <template x-if="current">
          <div class="editor-inner" @paste="onPaste($event)" @dragover="onDragOver($event)" @drop="onDrop($event)">
            <div class="toolbar">
              <span class="save-state" :class="attachError ? 'error' : saveState" x-text="attachError || saveLabel"></span>
              <div class="toolbar-actions">
                <button class="ghost" @mousedown.prevent @click="$refs.picker.click()" title="Add a picture or another file">Attach</button>
                <input type="file" multiple hidden x-ref="picker" @change="addFiles($event.target.files); $event.target.value = ''">
                <button class="ghost" @click="togglePreview()" x-text="preview ? 'Edit' : 'Preview'"></button>
                <button class="ghost" @click="flushSave().then(() => notesApi.showHistory(current.id))">History</button>
                <button class="ghost" @click="togglePin()" x-text="current.pinned ? 'Unpin' : 'Pin'"></button>
                <button class="ghost" @click="toggleArchive()" x-text="current.archived ? 'Restore' : 'Archive'"></button>
                <button class="ghost danger" @click="deleteCurrent()" x-text="confirmDelete ? 'Click again to delete' : 'Delete'"></button>
              </div>
            </div>
            <input class="title-input" placeholder="Untitled" x-model="current.title" @input="scheduleSave()">
            <div class="body-input" id="editor-body" data-placeholder="Start writing…" x-show="!preview"
                 x-init="NoteText($el)" x-effect="current && $el.show(current.id, current.body)"
                 @input="current.body = $el.value; scheduleSave()" @focusout="flushSave()"></div>
            <div class="body-preview" id="preview-body" x-show="preview"
                 x-effect="preview && $el.replaceChildren(Markdown.render(current?.body))"></div>
            <ul class="attached" x-show="!preview && attached().length">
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

function notesFeature() {
  return {
    ...noteAttachments(), // attach.js
    ...noteFormat(), // format.js
    notes: [],
    results: null,
    query: uiState.get('query', ''),
    selectedId: uiState.get('selectedId', null),
    showArchived: uiState.get('showArchived', false),
    current: null,
    saveState: 'saved',
    saveTimer: null,
    confirmDelete: false,
    preview: uiState.get('preview', false), // the note as formatted Markdown, not the text box

    async init() {
      await this.load();
      if (this.query.trim()) await this.runSearch();
      if (this.selectedId) await this.select(this.selectedId, { restoreCaret: true });
      this.$watch('query', (v) => uiState.set('query', v));
      // Tell other features (the status bar) how many notes are showing and the open note's stats.
      for (const key of ['notes', 'showArchived', 'wordCount', 'current?.id', 'current?.updated_at']) {
        this.$watch(key, () => this.announce());
      }
      this.announce();
      window.addEventListener('pagehide', () => this.rememberCaret());
    },

    announce() {
      const open = this.current;
      window.dispatchEvent(new CustomEvent('notes:status', {
        detail: {
          count: this.notes.length,
          archived: this.showArchived,
          words: open ? this.wordCount : null, // null = no note open
          edited: open ? open.updated_at : null, // ISO time of the open note's last save
        },
      }));
    },

    async load() {
      this.notes = await notesApi.list({ archived: this.showArchived, order_by: 'updated_at' });
    },

    get visibleNotes() {
      if (this.results) return this.results.filter((n) => n.archived === this.showArchived);
      return [...this.notes].sort(
        (a, b) => Number(b.pinned) - Number(a.pinned) || b.updated_at.localeCompare(a.updated_at),
      );
    },

    get wordCount() {
      const text = (this.current?.body || '').trim();
      return text ? text.split(/\s+/).length : 0;
    },

    get saveLabel() {
      return { saved: 'Saved', dirty: 'Editing…', saving: 'Saving…', error: 'Not saved, retrying' }[this.saveState];
    },

    async runSearch() {
      const q = this.query.trim();
      this.results = q ? await notesApi.search(q) : null;
    },

    clearSearch() {
      this.query = '';
      this.results = null;
    },

    async setArchived(value) {
      await this.flushSave();
      this.showArchived = value;
      uiState.set('showArchived', value);
      this.deselect();
      await this.load();
    },

    deselect() {
      this.current = null;
      this.selectedId = null;
      uiState.set('selectedId', null);
    },

    async select(id, { restoreCaret = false } = {}) {
      if (this.current && this.current.id !== id) await this.flushSave();
      const note = this.notes.find((n) => n.id === id) || (await notesApi.get(id));
      if (!note) return this.deselect();
      this.selectedId = id;
      uiState.set('selectedId', id);
      this.current = { ...note };
      this.saveState = 'saved';
      this.confirmDelete = false;
      if (restoreCaret) this.$nextTick(() => this.restoreCaret());
    },

    async createNote() {
      await this.flushSave();
      if (this.showArchived) await this.setArchived(false);
      this.clearSearch();
      if (this.preview) this.togglePreview(); // a new note is for typing in
      const note = await notesApi.upsert({ kind: 'note', title: '', body: '' });
      this.notes.unshift(note);
      await this.select(note.id);
      this.$nextTick(() => document.querySelector('.title-input')?.focus());
    },

    scheduleSave() {
      this.saveState = 'dirty';
      clearTimeout(this.saveTimer);
      this.saveTimer = setTimeout(() => this.flushSave(), 400);
    },

    async flushSave() {
      clearTimeout(this.saveTimer);
      if (!this.current || this.saveState === 'saved') return;
      const { id, title, body } = this.current;
      this.saveState = 'saving';
      try {
        const saved = await notesApi.upsert({ id, title, body });
        this.replace(saved);
        if (this.current && this.current.id === id) {
          this.current.updated_at = saved.updated_at;
          // Keep anything typed while the save was in flight.
          const unchanged = this.current.title === title && this.current.body === body;
          this.saveState = unchanged ? 'saved' : 'dirty';
          if (!unchanged) this.scheduleSave();
        }
      } catch (err) {
        console.error('Saving note failed', err);
        this.saveState = 'error';
        this.saveTimer = setTimeout(() => this.flushSave(), 2000);
      }
    },

    replace(item) {
      const i = this.notes.findIndex((n) => n.id === item.id);
      if (i >= 0) this.notes.splice(i, 1, item);
      else this.notes.unshift(item);
      if (this.results) {
        const j = this.results.findIndex((n) => n.id === item.id);
        if (j >= 0) this.results.splice(j, 1, item);
      }
    },

    togglePreview() {
      this.preview = !this.preview;
      uiState.set('preview', this.preview);
    },

    async togglePin() {
      await this.flushSave();
      const saved = await notesApi.upsert({ id: this.current.id, pinned: !this.current.pinned });
      this.current.pinned = saved.pinned;
      this.replace(saved);
    },

    async toggleArchive() {
      await this.flushSave();
      const saved = await notesApi.upsert({ id: this.current.id, archived: !this.current.archived });
      this.notes = this.notes.filter((n) => n.id !== saved.id);
      if (this.results) this.results = this.results.filter((n) => n.id !== saved.id);
      this.deselect();
    },

    async deleteCurrent() {
      if (!this.confirmDelete) {
        this.confirmDelete = true;
        setTimeout(() => (this.confirmDelete = false), 3000);
        return;
      }
      clearTimeout(this.saveTimer);
      const id = this.current.id;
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
