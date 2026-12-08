// How a note reads in the list: its title, a line of its text and when it was changed.
// noteFormat() is part of the notes component (notes.js).
function noteFormat() {
  return {
    displayTitle(note) {
      return note.title.trim() || 'Untitled';
    },

    snippet(note) {
      return withoutRefs(note.body).replace(/\s+/g, ' ').trim().slice(0, 90) || 'No additional text';
    },

    relativeTime(iso) {
      if (!iso) return '';
      const then = new Date(iso);
      const mins = Math.round((Date.now() - then.getTime()) / 60000);
      if (mins < 1) return 'just now';
      if (mins < 60) return `${mins} min ago`;
      const hours = Math.round(mins / 60);
      if (hours < 24) return `${hours} h ago`;
      if (hours < 48) return 'yesterday';
      return then.toLocaleDateString(undefined, { month: 'short', day: 'numeric', year: 'numeric' });
    },
  };
}
