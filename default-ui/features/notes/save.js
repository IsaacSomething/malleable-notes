// Saving the open note: while you type, and before it is left. A note that can't be saved stays
// open, so that its text is never thrown away. noteSaving() is part of the notes component (notes.js).
function noteSaving() {
  let queue = Promise.resolve(); // saves go one at a time, so an older text never arrives last
  return {
    saveState: 'saved', // saved | dirty | saving | error
    saveTimer: null,
    unsavedSince: null, // when the oldest text not yet sent was typed
    saveError: '', // why the last save failed
    held: false, // the note was kept open because it could not be saved

    // A method, not a getter: this object is spread into the component, which would call it once.
    saveLabel() {
      if (this.saveState === 'error') {
        const what = this.held ? 'Not saved, so this note stays open' : 'Not saved, retrying';
        return `${what}: ${this.saveError}`;
      }
      return { saved: 'Saved', dirty: 'Editing…', saving: 'Saving…' }[this.saveState];
    },

    // For a note that was just opened: it is as stored.
    nothingToSave() {
      clearTimeout(this.saveTimer);
      this.unsavedSince = null;
      this.saveState = 'saved';
      this.saveError = '';
      this.held = false;
    },

    // After a short pause in typing, and every 2 seconds while there is none.
    scheduleSave() {
      this.saveState = 'dirty';
      this.unsavedSince ??= Date.now();
      clearTimeout(this.saveTimer);
      const wait = Math.max(0, Math.min(400, this.unsavedSince + 2000 - Date.now()));
      this.saveTimer = setTimeout(() => this.flushSave(), wait);
    },

    // The page is going: a reload, one of the app's screens, or the app closing. Nothing can be
    // waited for, so what has not been saved is sent as it is.
    saveOnLeaving() {
      if (!this.current || this.saveState === 'saved') return;
      const { id, title, body } = this.current;
      notesApi.upsert({ id, title, body }).catch(() => {});
    },

    // Save the open note now. False if that failed; it is then tried again shortly.
    flushSave() {
      clearTimeout(this.saveTimer);
      queue = queue.then(() => this.sendSave());
      return queue;
    },

    async sendSave() {
      if (!this.current || this.saveState === 'saved') return true;
      const { id, title, body } = this.current;
      this.unsavedSince = null;
      this.saveState = 'saving';
      try {
        const saved = await notesApi.upsert({ id, title, body });
        this.replace(saved);
        if (this.current && this.current.id === id) {
          this.current.updated_at = saved.updated_at;
          this.held = false;
          // Keep anything typed while the save was in flight.
          const unchanged = this.current.title === title && this.current.body === body;
          this.saveState = unchanged ? 'saved' : 'dirty';
          if (!unchanged) this.scheduleSave();
        }
        return true;
      } catch (err) {
        console.error('Saving note failed', err);
        this.saveState = 'error';
        this.saveError = String(err?.message || err);
        clearTimeout(this.saveTimer);
        this.saveTimer = setTimeout(() => this.flushSave(), 2000);
        return false;
      }
    },

    // Called before the open note is left. False means: don't leave, its text could not be saved.
    async keepSaved() {
      while (this.current && this.saveState !== 'saved') {
        if (!(await this.flushSave())) {
          this.held = true;
          return false;
        }
      }
      return true;
    },
  };
}
