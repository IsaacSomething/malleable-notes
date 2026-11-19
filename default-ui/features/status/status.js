// Status bar: the slim strip along the bottom edge. It shows the AI's state, the last
// change an AI made to this interface (with Undo), and what the notes feature
// reports (the open note's word count and last-edited time, and the note count). The
// AI and UI facts come from window.appStatus (the core); the notes facts come from
// the `notes:status` event. Undo asks first (a confirm dialog). See FEATURES.md.

(() => {
  // The notes feature may announce before this one starts, so listen right away.
  let latestNotes = null;
  window.addEventListener('notes:status', (e) => (latestNotes = e.detail));

  Features.register({
    id: 'status',
    slot: 'footer',
    css: 'features/status/status.css',
    html: `
      <div class="statusbar" x-data="statusFeature()" x-cloak>
        <button class="sb-item sb-ai" :title="aiTitle" @click="appStatus.openCommandBar()">
          <span class="sb-dot" :class="ai.state"></span>
          <span x-text="aiLabel"></span>
        </button>
        <template x-if="change">
          <span class="sb-item sb-change" :title="change.summary">
            <span class="sb-clip" x-text="change.summary"></span>
            <span x-text="ago(change.time)"></span>
            <button class="sb-link" title="Undo this change (Ctrl+Shift+Z)" @click="askUndo()">Undo</button>
          </span>
        </template>
        <span class="sb-spacer"></span>
        <template x-if="notes && notes.words != null">
          <span class="sb-item" x-text="wordsLabel"></span>
        </template>
        <template x-if="notes && notes.edited">
          <span class="sb-item" x-text="'Edited ' + ago(notes.edited)"></span>
        </template>
        <template x-if="notes">
          <span class="sb-item" x-text="notesLabel"></span>
        </template>
        <dialog class="sb-confirm" x-ref="confirm" aria-labelledby="sb-confirm-title" @click="$event.target === $refs.confirm && closeUndo()" @close="asked = null">
          <div class="sb-confirm-body">
            <h2 id="sb-confirm-title">Undo this change?</h2>
            <p class="sb-confirm-what" x-text="asked"></p>
            <p class="sb-confirm-note">The interface goes back to how it was before this change. Your notes are not touched.</p>
            <div class="sb-confirm-actions">
              <button class="sb-btn" autofocus @click="closeUndo()">Cancel</button>
              <button class="sb-btn primary" @click="undo()">Undo</button>
            </div>
          </div>
        </dialog>
      </div>`,
  });

  window.statusFeature = function statusFeature() {
    return {
      ai: { state: 'idle', agent: '', message: null },
      change: null,
      notes: latestNotes,
      now: Date.now(),
      asked: null, // the change the confirm dialog is about, while it is open

      init() {
        const stop = window.appStatus?.onChange((s) => {
          this.ai = s.ai;
          this.change = s.last_ui_change;
        });
        window.addEventListener('notes:status', (e) => (this.notes = e.detail));
        // A newer change replaced the one being asked about: don't let a click undo something else.
        this.$watch('change', (c) => this.asked !== null && c?.summary !== this.asked && this.closeUndo());
        const timer = setInterval(() => (this.now = Date.now()), 30000); // keeps "3 min ago" fresh
        window.addEventListener('pagehide', () => {
          stop?.();
          clearInterval(timer);
        });
      },

      get aiLabel() {
        const { state, agent } = this.ai;
        if (state === 'unconfigured') return 'No AI connected';
        const word = { starting: 'starting…', busy: 'working…', error: 'error' }[state] || 'ready';
        return `${agent} · ${word}`;
      },

      get aiTitle() {
        if (this.ai.message) return this.ai.message;
        return this.ai.state === 'unconfigured' ? 'Open the AI panel to connect an AI' : 'Open or close the AI panel (Ctrl+K)';
      },

      get wordsLabel() {
        const w = this.notes.words;
        return `${w} ${w === 1 ? 'word' : 'words'}`;
      },

      get notesLabel() {
        const n = this.notes.count;
        const shown = n >= 1000 ? '1000+' : n;
        if (this.notes.archived) return `${shown} archived`;
        return `${shown} ${n === 1 ? 'note' : 'notes'}`;
      },

      ago(iso) {
        const mins = Math.max(0, Math.round((this.now - new Date(iso).getTime()) / 60000));
        if (mins < 1) return 'just now';
        if (mins < 60) return `${mins} min ago`;
        const hours = Math.round(mins / 60);
        return hours < 24 ? `${hours} h ago` : `${Math.round(hours / 24)} d ago`;
      },

      // The Undo link only asks: going back to the version before cannot itself be undone from here.
      askUndo() {
        if (!this.change) return;
        this.asked = this.change.summary;
        this.$refs.confirm.showModal();
      },

      closeUndo() {
        if (this.$refs.confirm.open) this.$refs.confirm.close();
        this.asked = null;
      },

      async undo() {
        this.closeUndo();
        try {
          await notesApi.revert(1); // the page reloads on its own
        } catch (err) {
          console.warn('Undo failed', err);
        }
      },
    };
  };
})();
