// A text box that draws attached pictures where the note's text refers to them (a <textarea> can
// only draw text). The text is unchanged: a picture is still ![name](attachment:<id>). To the code
// around it, it behaves like a textarea: value, selectionStart, selectionEnd, setSelectionRange(),
// focus() and "input" events.
//   <div x-init="NoteText($el)" x-effect="$el.show(note.id, note.body)" @input="note.body = $el.value">
(() => {
  const PICTURE = /!\[([^\]\n]*)\]\(attachment:([A-Za-z0-9-]+)\)/g;

  // The text that `node` stands for.
  function textOf(node) {
    if (node.nodeType === Node.TEXT_NODE) return node.data;
    if (node.nodeName === 'BR') return '\n';
    if (node.dataset?.ref) return node.dataset.ref;
    let out = '';
    for (const child of node.childNodes) {
      if (child.nodeName === 'DIV' && out && !out.endsWith('\n')) out += '\n'; // a line the browser wrapped
      out += textOf(child);
    }
    return out;
  }

  function picture([ref, name, id]) {
    const img = document.createElement('img');
    img.src = `/_attachments/${id}`;
    img.alt = name;
    img.title = 'Double-click to open';
    img.draggable = false;
    img.dataset.ref = ref;
    img.dataset.id = id;
    return img;
  }

  // The place in the page `at` characters into `parent`.
  function positionAt(parent, at) {
    const nodes = parent.childNodes;
    for (let i = 0; i < nodes.length; i++) {
      const length = textOf(nodes[i]).length;
      if (nodes[i].nodeType === Node.TEXT_NODE) {
        if (at <= length) return [nodes[i], at];
      } else if (at < length) {
        return nodes[i].nodeName === 'DIV' ? positionAt(nodes[i], at) : [parent, at ? i + 1 : i];
      }
      at -= length;
    }
    return [parent, nodes.length - (parent.lastChild?.nodeName === 'BR' ? 1 : 0)];
  }

  window.NoteText = (host) => {
    host.classList.add('note-text'); // styled in core/base.css
    let box; // the editable element inside `host`
    let shown = null; // which note's text it holds
    let cursor = [0, 0]; // where the cursor was when the box last had it
    const read = () => textOf(box).replace(/\n$/, ''); // the box ends in one spare line break

    // Always a new element: undo in a reused one brings back what it held before, even the text
    // of another note. A new element starts at the top, so when the same note is drawn again (a
    // picture came in, say) `keepScroll` puts the page back where it was.
    function draw(text, keepScroll) {
      const focused = host.contains(document.activeElement);
      const scrolled = host.scrollTop;
      box = document.createElement('div');
      box.contentEditable = 'plaintext-only';
      box.setAttribute('role', 'textbox');
      box.setAttribute('aria-multiline', 'true');
      box.setAttribute('aria-label', 'Note text');
      let at = 0;
      for (const found of text.matchAll(PICTURE)) {
        box.append(text.slice(at, found.index), picture(found));
        at = found.index + found[0].length;
      }
      box.append(text.slice(at), document.createElement('br'));
      host.replaceChildren(box);
      host.classList.toggle('empty', !text);
      cursor = [text.length, text.length];
      if (focused) host.focus();
      if (keepScroll) host.scrollTop = scrolled;
    }

    // How many characters of the text come before this place in the page.
    function offsetOf(node, offset) {
      const before = document.createRange();
      before.setStart(box, 0);
      before.setEnd(node, offset);
      return Math.min(textOf(before.cloneContents()).length, read().length);
    }

    function selected() {
      const picked = getSelection();
      if (picked.rangeCount && box.contains(picked.anchorNode) && box.contains(picked.focusNode)) {
        const range = picked.getRangeAt(0);
        cursor = [offsetOf(range.startContainer, range.startOffset), offsetOf(range.endContainer, range.endOffset)];
      }
      return cursor;
    }

    Object.defineProperties(host, {
      value: { get: read },
      selectionStart: { get: () => selected()[0] },
      selectionEnd: { get: () => selected()[1] },
    });

    // Show a note's text; `key` says which note, so that undo never crosses notes.
    host.show = (key, text) => {
      text = String(text ?? '').replace(/\r\n?/g, '\n');
      if (key === shown && text === read()) return;
      const same = key === shown;
      shown = key;
      draw(text, same);
    };

    host.setSelectionRange = (start, end) => {
      const range = document.createRange();
      range.setStart(...positionAt(box, start));
      range.setEnd(...positionAt(box, end));
      getSelection().removeAllRanges();
      getSelection().addRange(range);
      cursor = [start, end];
    };

    host.focus = () => {
      const at = cursor;
      box.focus();
      host.setSelectionRange(...at);
    };

    // Pasted lines are put in one by one: the browser would wrap them in elements of its own.
    host.addEventListener('beforeinput', (e) => {
      if (e.inputType !== 'insertFromPaste' && e.inputType !== 'insertText') return;
      const text = e.dataTransfer?.getData('text/plain') || e.data || '';
      if (!/[\r\n]/.test(text) && !text.match(PICTURE)) return; // the browser does these right
      e.preventDefault();
      text.split(/\r\n?|\n/).forEach((line, i) => {
        if (i) document.execCommand('insertLineBreak');
        if (line) document.execCommand('insertText', false, line);
      });
    });

    host.addEventListener('input', () => {
      const [start, end] = selected();
      // A reference that arrived as text (pasted, say) is drawn as its picture.
      if ((read().match(PICTURE)?.length || 0) !== box.querySelectorAll('img').length) {
        draw(read(), true);
        host.setSelectionRange(start, end);
      }
      host.classList.toggle('empty', !read());
    });
    host.addEventListener('keyup', selected);
    host.addEventListener('mouseup', selected);

    // Copying takes a picture along as its reference, so it can be pasted elsewhere in a note.
    const copy = (e) => {
      const [start, end] = selected();
      if (start === end) return;
      e.preventDefault();
      e.clipboardData.setData('text/plain', read().slice(start, end));
      if (e.type === 'cut') document.execCommand('delete');
    };
    host.addEventListener('copy', copy);
    host.addEventListener('cut', copy);
    host.addEventListener('dragstart', (e) => e.preventDefault()); // dragging would lose pictures

    host.addEventListener('dblclick', (e) => {
      const id = e.target.dataset?.id;
      if (id) notesApi.openAttachment(id).catch((err) => console.error('Opening the picture failed', err));
    });

    draw('');
  };
})();
