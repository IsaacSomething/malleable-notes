// Markdown for the AI panel's replies. AIs answer in Markdown (bold, lists, code, tables), and the
// panel shows it formatted instead of as raw asterisks and dashes.
//
// It is a small renderer for the parts AIs actually use, written for this page. It builds DOM nodes
// and never parses HTML, so nothing in a reply (which can quote note text or file contents) can
// become markup or script: HTML in a reply shows as text. Links show their words, with the address
// in a tooltip, and are not clickable (the panel never navigates anywhere). Images show as their
// description (the panel loads nothing from outside).
//
// Supported: paragraphs (a single line break is kept), # headings, **bold**, *italic*, ~~struck~~,
// `code`, fenced code blocks, - and 1. lists (nested by indentation), > quotes, --- rules, and
// | tables |. A reply that is still arriving renders as far as it goes (an open code block is shown
// as a code block, an unclosed ** as plain text until its partner arrives).
(() => {
  const el = (tag, cls) => {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    return e;
  };

  // ------------------------------------------------------------ inline

  const ESCAPABLE = /[\\`*_{}[\]()#+\-.!~|>]/;
  const space = (c) => c === undefined || /\s/.test(c);

  // Where the `marker` closing one that opened just before `from` is, or -1. A closing marker
  // follows text, not a space; a single * or _ is not half of a ** or __; and an _ inside a word
  // (snake_case) closes nothing.
  function closing(text, marker, from) {
    for (let at = text.indexOf(marker, from); at !== -1; at = text.indexOf(marker, at + 1)) {
      const before = text[at - 1];
      const after = text[at + marker.length];
      if (at === from || space(before)) continue;
      if (marker.length === 1 && (after === marker || before === marker)) continue;
      if (marker[0] === '_' && after !== undefined && /\w/.test(after)) continue;
      return at;
    }
    return -1;
  }

  function inline(text, parent) {
    let plain = '';
    const flush = () => {
      if (plain) parent.append(plain);
      plain = '';
    };
    const wrap = (tag, inner) => {
      flush();
      const e = el(tag);
      inline(inner, e);
      parent.append(e);
    };
    let i = 0;
    while (i < text.length) {
      const c = text[i];
      const next = text[i + 1];
      // \* and the like: the character itself.
      if (c === '\\' && next !== undefined && ESCAPABLE.test(next)) {
        plain += next;
        i += 2;
        continue;
      }
      // `code`, or ``code with a ` in it``.
      if (c === '`') {
        let n = 1;
        while (text[i + n] === '`') n++;
        const end = text.indexOf('`'.repeat(n), i + n);
        if (end !== -1) {
          flush();
          const code = el('code');
          code.textContent = text.slice(i + n, end).replace(/^ (.+) $/, '$1');
          parent.append(code);
          i = end + n;
        } else {
          plain += '`'.repeat(n);
          i += n;
        }
        continue;
      }
      // **bold**, __bold__, ~~struck~~ (a __ inside a word is just underscores).
      if ((c === '*' || c === '_' || c === '~') && next === c && !(c === '_' && /\w/.test(text[i - 1] || ''))) {
        const end = space(text[i + 2]) ? -1 : closing(text, c + c, i + 2);
        if (end !== -1) {
          wrap(c === '~' ? 'del' : 'strong', text.slice(i + 2, end));
          i = end + 2;
        } else {
          plain += c + c;
          i += 2;
        }
        continue;
      }
      // *italic*, _italic_ (an _ inside a word is just an underscore).
      if ((c === '*' || c === '_') && !space(next) && !(c === '_' && /\w/.test(text[i - 1] || ''))) {
        const end = closing(text, c, i + 1);
        if (end !== -1) {
          wrap('em', text.slice(i + 1, end));
          i = end + 1;
          continue;
        }
      }
      // [words](address) and ![description](address).
      if (c === '[' || (c === '!' && next === '[')) {
        const open = c === '!' ? i + 1 : i;
        const close = text.indexOf(']', open + 1);
        const end = close !== -1 && text[close + 1] === '(' ? text.indexOf(')', close + 2) : -1;
        if (end !== -1) {
          flush();
          const label = text.slice(open + 1, close);
          const span = el('span', c === '!' ? 'md-image' : 'md-link');
          span.title = text.slice(close + 2, end).trim();
          if (c === '!') span.textContent = label ? `Image: ${label}` : 'Image';
          else inline(label, span);
          parent.append(span);
          i = end + 1;
          continue;
        }
      }
      plain += c;
      i++;
    }
    flush();
  }

  /** Lines of text, with each line break after the first kept as a <br>. */
  function inlineLines(lines, parent) {
    lines.forEach((line, n) => {
      if (n) parent.append(el('br'));
      inline(line, parent);
    });
  }

  // ------------------------------------------------------------ blocks

  const FENCE = /^ {0,3}(`{3,}|~{3,})/;
  const HEADING = /^ {0,3}(#{1,6})\s+(.*?)(?:\s+#+)?\s*$/;
  const RULE = /^ {0,3}([-*_])(?:\s*\1){2,}\s*$/;
  const QUOTE = /^ {0,3}>\s?(.*)$/;
  const ITEM = /^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$/;
  const TABLE_RULE = /^\s*\|?\s*:?-+:?\s*(?:\|\s*:?-+:?\s*)*\|?\s*$/;

  const blank = (line) => line === undefined || !line.trim();
  const tableStart = (line, next) =>
    line.includes('|') && next !== undefined && next.includes('|') && next.includes('-') && TABLE_RULE.test(next);
  const startsBlock = (line, next) =>
    FENCE.test(line) || HEADING.test(line) || RULE.test(line) || QUOTE.test(line) || ITEM.test(line) || tableStart(line, next);

  function blocks(lines, parent) {
    let i = 0;
    while (i < lines.length) {
      const line = lines[i];
      if (blank(line)) {
        i++;
        continue;
      }
      let m;
      if ((m = FENCE.exec(line))) {
        // Until a line of at least as many of the same character, or the end (still arriving).
        const fence = new RegExp(`^ {0,3}\\${m[1][0]}{${m[1].length},}\\s*$`);
        const body = [];
        for (i++; i < lines.length && !fence.test(lines[i]); i++) body.push(lines[i]);
        i++;
        const pre = el('pre');
        const code = el('code');
        code.textContent = body.join('\n');
        pre.append(code);
        parent.append(pre);
      } else if ((m = HEADING.exec(line))) {
        const h = el(`h${m[1].length}`);
        inline(m[2], h);
        parent.append(h);
        i++;
      } else if (RULE.test(line)) {
        parent.append(el('hr'));
        i++;
      } else if (QUOTE.test(line)) {
        const inner = [];
        for (; i < lines.length && QUOTE.test(lines[i]); i++) inner.push(QUOTE.exec(lines[i])[1]);
        const quote = el('blockquote');
        blocks(inner, quote);
        parent.append(quote);
      } else if (tableStart(line, lines[i + 1])) {
        i = table(lines, i, parent);
      } else if (ITEM.test(line)) {
        i = list(lines, i, parent);
      } else {
        // A paragraph: up to a blank line or the start of another kind of block.
        const para = [line.trim()];
        for (i++; i < lines.length && !blank(lines[i]) && !startsBlock(lines[i], lines[i + 1]); i++) para.push(lines[i].trim());
        const p = el('p');
        inlineLines(para, p);
        parent.append(p);
      }
    }
  }

  // A list starting at line `i`; returns the line after it. Deeper-indented items make a list inside
  // the item above them, and a blank line between items doesn't end the list.
  function list(lines, i, parent) {
    const first = ITEM.exec(lines[i]);
    const indent = first[1].length;
    const ordered = /\d/.test(first[2]);
    const listEl = el(ordered ? 'ol' : 'ul');
    if (ordered && parseInt(first[2], 10) !== 1) listEl.start = parseInt(first[2], 10);
    while (i < lines.length) {
      if (blank(lines[i])) {
        const after = ITEM.exec(lines[i + 1] || '');
        if (after && after[1].length >= indent) {
          i++;
          continue;
        }
        break;
      }
      const m = ITEM.exec(lines[i]);
      if (!m || m[1].length < indent) break;
      if (m[1].length > indent && listEl.lastElementChild) {
        i = list(lines, i, listEl.lastElementChild);
        continue;
      }
      if (/\d/.test(m[2]) !== ordered) break; // the other kind of list starts here
      const item = [m[3]];
      for (i++; i < lines.length && !blank(lines[i]) && !startsBlock(lines[i], lines[i + 1]); i++) item.push(lines[i].trim());
      const li = el('li');
      inlineLines(item, li);
      listEl.append(li);
    }
    parent.append(listEl);
    return i;
  }

  function cells(line) {
    let s = line.trim();
    if (s.startsWith('|')) s = s.slice(1);
    if (s.endsWith('|') && !s.endsWith('\\|')) s = s.slice(0, -1);
    return s.split(/(?<!\\)\|/).map((c) => c.trim().replace(/\\\|/g, '|'));
  }

  // A table starting at line `i` (its header; the next line is the |---|---| rule); returns the line
  // after it. It scrolls sideways on its own when it is wider than the panel.
  function table(lines, i, parent) {
    const head = cells(lines[i]);
    const align = cells(lines[i + 1]).map((c) =>
      c.startsWith(':') && c.endsWith(':') ? 'center' : c.endsWith(':') ? 'right' : '',
    );
    const row = (values, tag) => {
      const tr = el('tr');
      head.forEach((_, n) => {
        const cell = el(tag);
        if (align[n]) cell.style.textAlign = align[n];
        inline(values[n] ?? '', cell);
        tr.append(cell);
      });
      return tr;
    };
    const t = el('table');
    const thead = el('thead');
    thead.append(row(head, 'th'));
    const tbody = el('tbody');
    for (i += 2; i < lines.length && !blank(lines[i]) && lines[i].includes('|'); i++) tbody.append(row(cells(lines[i]), 'td'));
    t.append(thead, tbody);
    const scroller = el('div', 'md-table');
    scroller.append(t);
    parent.append(scroller);
    return i;
  }

  /** The reply `text` as formatted nodes, ready to put in the conversation. */
  function render(text) {
    const out = document.createDocumentFragment();
    blocks(String(text ?? '').replace(/\r\n?/g, '\n').split('\n'), out);
    return out;
  }

  window.Markdown = Object.freeze({ render });
})();
