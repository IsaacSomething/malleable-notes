// Attached files in the note editor: pasting and dropping them, and the list of files. There is no
// button for it.
// The app keeps the files (notesApi.attach); a note's text refers to one as ![name](attachment:<id>)
// for a picture and [name](attachment:<id>) for anything else. The text box draws the pictures
// (core/note-text.js). noteAttachments() is part of the notes component (notes.js).
const ATTACHMENT_REF = /(!?)\[([^\]\n]*)\]\(attachment:([A-Za-z0-9-]+)\)/g;

// The text with each reference reduced to its name, for the note list.
const withoutRefs = (text) => text.replace(ATTACHMENT_REF, '$2');

function noteAttachments() {
  return {
    attachError: '',

    // The files the open note refers to, other than pictures, each once, in order.
    attached() {
      const found = new Map();
      for (const [, bang, name, id] of (this.current?.body || '').matchAll(ATTACHMENT_REF)) {
        if (!bang) found.set(id, { id, name: name || 'File' });
      }
      return [...found.values()];
    },

    // The app asks first, then opens the file in another program.
    openAttached(id) {
      notesApi.openAttachment(id).catch((err) => console.error('Opening the file failed', err));
    },

    onPaste(e) {
      // Text wins: a copied paragraph often brings a picture of itself along.
      const files = [...(e.clipboardData?.files || [])];
      if (!files.length || e.clipboardData.getData('text/plain')) return;
      e.preventDefault();
      this.addFiles(files);
    },

    // Only file drags are taken over; dragging text around the editor works as usual.
    onDragOver(e) {
      if (e.dataTransfer.types.includes('Files')) e.preventDefault();
    },

    onDrop(e) {
      if (!e.dataTransfer.files.length) return;
      e.preventDefault();
      this.addFiles(e.dataTransfer.files);
    },

    async addFiles(list) {
      const files = [...list]; // before the first wait: a drop's list is empty once the event is over
      const id = this.current?.id;
      if (!id) return;
      this.attachError = '';
      for (const file of files) {
        try {
          const added = await notesApi.attach(id, file);
          const picture = added.mime.startsWith('image/');
          const name = added.name.replace(/[\[\]]/g, '');
          const label = picture ? name.replace(/\.[^.]*$/, '') : name;
          await this.insertLine(id, `${picture ? '!' : ''}[${label}](${added.ref})`);
        } catch (err) {
          this.attachError = `Not attached: ${err.message || err}`;
          setTimeout(() => (this.attachError = ''), 6000);
        }
      }
    },

    // Put `line` on a line of its own where the cursor is.
    async insertLine(id, line) {
      if (this.current?.id !== id) {
        // Another note was opened while the file was being taken in: add it to the end of its own.
        const note = await notesApi.get(id);
        if (note) this.replace(await notesApi.upsert({ id, body: `${note.body.replace(/\n?$/, '\n')}${line}\n` }));
        return;
      }
      const box = document.getElementById('editor-body');
      const body = this.current.body;
      const at = box ? box.selectionEnd : body.length;
      const before = body.slice(0, at);
      const added = `${before && !before.endsWith('\n') ? '\n' : ''}${line}\n`;
      this.current.body = before + added + body.slice(at).replace(/^\n/, '');
      this.scheduleSave();
      this.countSoon();
      await this.$nextTick();
      box?.setSelectionRange(at + added.length, at + added.length);
      // Show the picture if it landed below the visible part. It has no height until it has loaded.
      const picture = [...(box?.querySelectorAll('img') || [])].reverse().find((img) => img.dataset.ref === line);
      if (picture) {
        await picture.decode().catch(() => {});
        picture.scrollIntoView({ block: 'nearest' });
      }
    },
  };
}
