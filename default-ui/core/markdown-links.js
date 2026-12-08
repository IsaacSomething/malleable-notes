// The links of core/markdown.js (load this before it): web addresses, which the app asks about
// before opening them in the browser, and files attached to a note (attachment:<id>), shown if
// written as an image and linked otherwise. Other images show as their description (the app loads
// nothing from outside).
(() => {
  const el = (tag) => document.createElement(tag);

  const BARE = /^(?:https?:\/\/|www\.)[^\s<>"`]+/i;

  // The web address `target` points to, or null if it is not one.
  const webAddress = (target) => {
    const first = target.trim().split(/\s+/)[0] || ''; // [words](address "title")
    if (/^https?:\/\//i.test(first)) return first;
    return /^www\./i.test(first) ? 'https://' + first : null;
  };

  // Where the attached file `target` refers to is served from, or null if it is not one.
  const attachedFile = (target) => {
    const m = /^attachment:([A-Za-z0-9-]+)$/.exec(target.trim());
    return m ? `/_attachments/${m[1]}` : null;
  };

  // Where the ) closing the ( at `open` is, allowing for pairs inside the address, or -1.
  function closingParen(text, open) {
    for (let at = open, depth = 0; at < text.length; at++) {
      if (text[at] === '(') depth++;
      else if (text[at] === ')' && --depth === 0) return at;
    }
    return -1;
  }

  // A bare address without the punctuation of the sentence around it.
  function trimAddress(found) {
    let s = found.replace(/[.,;:!?'*_~\]]+$/, '');
    while (s.endsWith(')') && s.split('(').length < s.split(')').length) s = s.slice(0, -1);
    return s;
  }

  // A web address written as it is at the start of `text`: the link and the characters it takes.
  function bare(text) {
    const found = BARE.exec(text);
    if (!found) return null;
    const shown = trimAddress(found[0]);
    const node = el('a');
    node.href = node.title = webAddress(shown);
    node.textContent = shown;
    return { node, length: shown.length };
  }

  // [words](address) or ![description](address) at `i`: the element and where it ends, or null.
  // `inline(text, parent, inLink)` fills in the words.
  function written(text, i, inLink, inline) {
    const open = text[i] === '!' ? i + 1 : i;
    const close = text.indexOf(']', open + 1);
    const end = close !== -1 && text[close + 1] === '(' ? closingParen(text, close + 1) : -1;
    if (end === -1) return null;
    const label = text.slice(open + 1, close);
    const target = text.slice(close + 2, end);
    const image = open !== i;
    const file = attachedFile(target);
    let node;
    if (image && !file) {
      node = el('em');
      node.textContent = label ? `Image: ${label}` : 'Image';
    } else {
      // Only web addresses and attached files are clickable; anything else shows its words.
      const address = inLink ? null : file || webAddress(target);
      node = el(address ? 'a' : 'span');
      if (address) node.href = address;
      if (!file) node.title = address || target.trim();
      if (image) {
        const picture = el('img');
        picture.src = file;
        picture.alt = label;
        node.append(picture);
      } else {
        inline(label || (file ? 'File' : ''), node, true);
      }
    }
    return { node, end: end + 1 };
  }

  window.MarkdownLinks = Object.freeze({ bare, written });
})();
