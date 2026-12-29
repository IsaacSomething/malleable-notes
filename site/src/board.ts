// The sample note's tasks: a checklist until the demo AI turns it into a Kanban board, and a
// board you can work after that. Drag cards or use the arrow keys, add, edit and remove them.
// The tasks are the note's data, so undoing the board changes how they are shown and keeps
// what you did to them, as the app does.
import { animate, stagger, utils } from 'animejs';
import { type Column, TASKS } from './content';
import { el, reducedMotion } from './dom';

export type { Column };

const COLUMNS: [Column, string][] = [
  ['todo', 'To do'],
  ['doing', 'Doing'],
  ['done', 'Done'],
];

/** How far a mouse moves before a press is a drag and not a click. */
const SLACK = 5;
/** How long a finger rests on a card before it lifts. A finger that moves sooner is scrolling. */
const HOLD = 220;

interface Point {
  x: number;
  y: number;
}

interface Drag {
  card: HTMLElement;
  pointer: number;
  touch: boolean;
  start: Point;
  at: Point;
  hold: number;
  frame: number;
  /** Set once the card is off the board: the copy under the pointer, and where it came from. */
  lifted?: { ghost: HTMLElement; grab: Point; list: Element; next: Element | null };
}

export function createBoard(sheet: HTMLElement, scroller: HTMLElement) {
  const checklist = sheet.querySelector<HTMLElement>('.checklist')!;
  const board = sheet.querySelector<HTMLElement>('.board')!;
  const said = sheet.querySelector<HTMLElement>('[aria-live]')!;

  const lanes = {} as Record<Column, HTMLElement>;
  const counts = {} as Record<Column, HTMLElement>;
  /** Each column's cards in order, remembered while they are shown as a list. */
  const order: Record<Column, HTMLElement[]> = { todo: [], doing: [], done: [] };
  let shown = false;
  let made = 0;

  const cards = () => [...sheet.querySelectorAll<HTMLElement>('.task')];
  const textOf = (card: Element) => card.querySelector('.task-text')!.textContent ?? '';

  function setColumn(card: Element, column: Column) {
    for (const [id] of COLUMNS) card.classList.toggle(id, id === column);
  }

  function makeCard(text: string, column: Column) {
    const card = el('li', 'task');
    card.dataset.order = String(made++);
    card.append(el('span', 'mark'), el('span', 'task-text', text));
    setColumn(card, column);
    return card;
  }

  for (const [id, label] of COLUMNS) {
    const col = el('div', 'col');
    const head = el('h4', '', label);
    counts[id] = el('span');
    head.append(counts[id]);
    lanes[id] = el('ul');
    lanes[id].setAttribute('aria-label', label);
    const add = el('button', 'link add', 'Add a card');
    add.type = 'button';
    add.dataset.add = id;
    col.append(head, lanes[id], add);
    board.append(col);
  }
  checklist.replaceChildren(); // the page arrives with the list written out; make it live
  for (const [text, column] of TASKS) {
    const card = makeCard(text, column);
    order[column].push(card);
    checklist.append(card);
  }

  /** A card is whatever the column it sits in says it is. */
  function refresh() {
    for (const [id] of COLUMNS) {
      for (const card of lanes[id].children) setColumn(card, id);
      counts[id].textContent = String(lanes[id].children.length);
    }
  }

  /** Make a change to the layout, then let each card travel from where it was to where it is. */
  function glide(change: () => void, { duration = 220, each = 0 } = {}) {
    const from = new Map(cards().map((card) => [card, card.getBoundingClientRect()]));
    const fromHeight = sheet.offsetHeight;
    // Drop anything still moving, so the new places are measured at rest.
    utils.remove([sheet, ...from.keys()]);
    for (const node of [sheet, ...from.keys()]) node.removeAttribute('style');
    change();
    if (reducedMotion) return;

    const toHeight = sheet.offsetHeight;
    if (toHeight !== fromHeight) {
      animate(sheet, {
        height: [fromHeight, toHeight],
        duration,
        ease: 'inOut(3)',
        onComplete: () => sheet.removeAttribute('style'),
      });
    }
    cards().forEach((card, i) => {
      const was = from.get(card);
      if (!was) return;
      const now = card.getBoundingClientRect();
      if (was.left === now.left && was.top === now.top) return;
      animate(card, {
        x: [was.left - now.left, 0],
        y: [was.top - now.top, 0],
        delay: i * each,
        duration,
        ease: 'inOut(3)',
        onComplete: () => card.removeAttribute('style'),
      });
    });
  }

  function show(on: boolean) {
    if (on === shown) return;
    cancelDrag();
    finishEdit(true);
    if (!on) {
      for (const [id] of COLUMNS) order[id] = [...lanes[id].children] as HTMLElement[];
    }
    shown = on;

    glide(
      () => {
        sheet.classList.toggle('as-board', on);
        if (on) {
          for (const [id] of COLUMNS) lanes[id].append(...order[id]);
          refresh();
          for (const card of cards()) card.tabIndex = 0;
        } else {
          const written = Object.values(order).flat();
          checklist.append(...written.sort((a, b) => Number(a.dataset.order) - Number(b.dataset.order)));
          for (const card of written) card.removeAttribute('tabindex');
        }
      },
      { duration: 750, each: 55 },
    );
    if (on && !reducedMotion) {
      const furniture = board.querySelectorAll<HTMLElement>('h4, .add');
      animate(furniture, { opacity: [0, 1], delay: stagger(60, { start: 350 }), duration: 450, ease: 'out(2)' });
    }
  }

  // ---------------------------------------------------------------- moving and removing

  function place(card: HTMLElement, list: Element, next: Element | null) {
    if (card.parentElement === list && card.nextElementSibling === next) return;
    glide(() => {
      list.insertBefore(card, next);
      refresh();
    });
  }

  /** Say where a card ended up, for people who can't see it move. */
  function announce(card: Element) {
    const list = card.parentElement!;
    const label = list.getAttribute('aria-label');
    const index = [...list.children].indexOf(card) + 1;
    said.textContent = `${textOf(card)}: ${label}, ${index} of ${list.children.length}`;
  }

  function remove(card: HTMLElement, moveFocus = false) {
    if (editing?.card === card) editing = null;
    const neighbour = (card.nextElementSibling ?? card.previousElementSibling) as HTMLElement | null;
    const add = card.closest('.col')!.querySelector<HTMLElement>('.add')!;
    said.textContent = textOf(card) ? `Removed ${textOf(card)}` : '';
    glide(() => {
      card.remove();
      refresh();
    });
    if (moveFocus) (neighbour ?? add).focus({ preventScroll: true });
  }

  /** One arrow key: up and down within a column, left and right to the next one. */
  function step(card: HTMLElement, key: string) {
    const list = card.parentElement!;
    if (key === 'ArrowUp' && card.previousElementSibling) place(card, list, card.previousElementSibling);
    if (key === 'ArrowDown' && card.nextElementSibling) place(card, list, card.nextElementSibling.nextElementSibling);
    if (key === 'ArrowLeft' || key === 'ArrowRight') {
      const lane = COLUMNS.findIndex(([id]) => lanes[id] === list);
      const target = COLUMNS[lane + (key === 'ArrowLeft' ? -1 : 1)];
      const index = [...list.children].indexOf(card);
      if (target) place(card, lanes[target[0]], lanes[target[0]].children[index] ?? null);
    }
    card.focus({ preventScroll: true });
    card.scrollIntoView({ block: 'nearest' });
    announce(card);
  }

  // ---------------------------------------------------------------- editing

  let editing: { card: HTMLElement; input: HTMLInputElement; before: string; removeButton: HTMLElement } | null = null;

  function edit(card: HTMLElement) {
    if (editing?.card === card) return;
    finishEdit(true);
    const label = card.querySelector<HTMLElement>('.task-text')!;
    const input = el('input');
    input.value = textOf(card);
    input.maxLength = 60;
    input.placeholder = 'What needs doing?';
    input.setAttribute('aria-label', 'Task');
    const removeButton = el('button', 'link remove', 'Remove');
    removeButton.type = 'button';
    editing = { card, input, before: input.value, removeButton };
    card.classList.add('editing');
    label.replaceChildren(input);
    card.append(removeButton);
    input.focus();
  }

  /** Close the open card. `keep`: take what was typed, unless that is nothing. */
  function finishEdit(keep: boolean) {
    if (!editing) return;
    const { card, input, before, removeButton } = editing;
    editing = null; // first, so the focus changes below are not taken as another finish
    const text = (keep && input.value.trim()) || before;
    if (!text) return remove(card); // added, then left empty
    card.classList.remove('editing');
    card.querySelector('.task-text')!.textContent = text;
    removeButton.remove();
  }

  // ---------------------------------------------------------------- dragging

  let drag: Drag | null = null;
  /** The click that follows a drag must not open the card. */
  let wasDragged = false;

  function lift() {
    if (!drag) return;
    const { card, start } = drag;
    const box = card.getBoundingClientRect();
    const ghost = card.cloneNode(true) as HTMLElement;
    ghost.classList.add('ghost');
    ghost.removeAttribute('style');
    ghost.removeAttribute('tabindex');
    ghost.setAttribute('aria-hidden', 'true');
    ghost.style.width = `${box.width}px`;
    // On the body: an animated parent would otherwise move the point it is placed from.
    document.body.append(ghost);
    drag.lifted = {
      ghost,
      grab: { x: start.x - box.left, y: start.y - box.top },
      list: card.parentElement!,
      next: card.nextElementSibling,
    };
    wasDragged = true;
    card.classList.add('lifted');
    document.body.classList.add('dragging');
    follow();
    drag.frame = requestAnimationFrame(autoScroll);
  }

  /** Keep the copy under the pointer, and the card's gap where it would land. */
  function follow() {
    if (!drag?.lifted) return;
    const { card, at, lifted } = drag;
    lifted.ghost.style.left = `${at.x - lifted.grab.x}px`;
    lifted.ghost.style.top = `${at.y - lifted.grab.y}px`;

    const col = document.elementFromPoint(at.x, at.y)?.closest('.col');
    if (!col || !board.contains(col)) return;
    const list = col.querySelector('ul')!;
    const top = list.getBoundingClientRect().top;
    // Offsets, not boxes: cards still gliding aside must not change the answer.
    const next = ([...list.children] as HTMLElement[]).find(
      (other) => other !== card && at.y < top + other.offsetTop + other.offsetHeight / 2,
    );
    place(card, list, next ?? null);
    const column = COLUMNS.find(([id]) => lanes[id] === list)![0];
    setColumn(lifted.ghost, column);
  }

  /** Near the top or bottom of the page, scroll it if the board carries on past that edge. */
  function autoScroll() {
    if (!drag?.lifted) return;
    const view = scroller.getBoundingClientRect();
    const area = board.getBoundingClientRect();
    let speed = 0;
    if (drag.at.y < view.top + 56 && area.top < view.top) speed = -9;
    if (drag.at.y > view.bottom - 56 && area.bottom > view.bottom) speed = 9;
    if (speed) {
      scroller.scrollTop += speed;
      follow();
    }
    drag.frame = requestAnimationFrame(autoScroll);
  }

  /** Stop watching the pointer. The caller deals with whatever was lifted. */
  function release() {
    if (!drag) return;
    clearTimeout(drag.hold);
    cancelAnimationFrame(drag.frame);
    drag = null;
    document.body.classList.remove('dragging');
    removeEventListener('pointermove', onMove);
    removeEventListener('pointerup', onUp);
    removeEventListener('pointercancel', cancelDrag);
    removeEventListener('keydown', onDragKey);
  }

  function onMove(event: PointerEvent) {
    if (!drag || event.pointerId !== drag.pointer) return;
    drag.at = { x: event.clientX, y: event.clientY };
    if (drag.lifted) return follow();
    const far = Math.hypot(drag.at.x - drag.start.x, drag.at.y - drag.start.y);
    if (drag.touch) {
      if (far > 10) release(); // scrolling
    } else if (far > SLACK) lift();
  }

  function onUp(event: PointerEvent) {
    if (!drag || event.pointerId !== drag.pointer) return;
    const { card, lifted } = drag;
    release();
    if (!lifted) return; // a plain click or tap, handled as one
    announce(card);

    const { ghost } = lifted;
    const done = () => {
      ghost.remove();
      if (drag?.card !== card) card.classList.remove('lifted');
    };
    if (reducedMotion) return done();
    const list = card.parentElement!.getBoundingClientRect();
    animate(ghost, {
      left: list.left + card.offsetLeft,
      top: list.top + card.offsetTop,
      duration: 200,
      ease: 'out(3)',
      onComplete: done,
    });
  }

  /** Esc, the browser taking the pointer, or the board going away: put the card back. */
  function cancelDrag() {
    if (!drag) return;
    const { card, lifted } = drag;
    release();
    if (!lifted) return;
    lifted.ghost.remove();
    card.classList.remove('lifted');
    place(card, lifted.list, lifted.next);
  }

  function onDragKey(event: KeyboardEvent) {
    if (event.key === 'Escape') cancelDrag();
  }

  board.addEventListener('pointerdown', (event) => {
    wasDragged = false;
    const card = (event.target as Element).closest<HTMLElement>('.task');
    if (!card || drag || event.button !== 0 || card.classList.contains('editing')) return;
    const point = { x: event.clientX, y: event.clientY };
    const touch = event.pointerType === 'touch';
    drag = { card, touch, pointer: event.pointerId, start: point, at: point, frame: 0, hold: 0 };
    if (touch) drag.hold = window.setTimeout(lift, HOLD);
    addEventListener('pointermove', onMove);
    addEventListener('pointerup', onUp);
    addEventListener('pointercancel', cancelDrag);
    addEventListener('keydown', onDragKey);
  });
  // Once a card is lifted under a finger, the finger moves the card and not the page.
  board.addEventListener('touchmove', (event) => drag?.lifted && event.preventDefault(), { passive: false });
  board.addEventListener('contextmenu', (event) => drag?.touch && event.preventDefault());

  // ---------------------------------------------------------------- clicks and keys

  // These buttons must not take the focus from an open card before their click arrives.
  board.addEventListener('mousedown', (event) => {
    if ((event.target as Element).closest('.add, .remove')) event.preventDefault();
  });

  board.addEventListener('click', (event) => {
    const target = event.target as Element;
    const add = target.closest<HTMLElement>('[data-add]');
    if (add) {
      finishEdit(true);
      const column = add.dataset.add as Column;
      const card = makeCard('', column);
      card.tabIndex = 0;
      glide(() => {
        lanes[column].append(card);
        refresh();
      });
      return edit(card);
    }
    if (target.closest('.remove')) {
      if (editing) remove(editing.card, true);
      return;
    }
    const card = target.closest<HTMLElement>('.task');
    if (card && !wasDragged) edit(card);
  });

  board.addEventListener('focusout', (event) => {
    if (editing && !editing.card.contains(event.relatedTarget as Node | null)) finishEdit(true);
  });

  board.addEventListener('keydown', (event) => {
    const target = event.target as HTMLElement;
    if (editing?.card.contains(target)) {
      const { card, input } = editing;
      const save = event.key === 'Enter' && target === input && !event.isComposing;
      if (!save && event.key !== 'Escape') return;
      event.preventDefault();
      finishEdit(save);
      if (card.isConnected) card.focus({ preventScroll: true });
      return;
    }
    if (!target.matches('.task') || event.ctrlKey || event.metaKey || event.altKey) return;
    if (event.key === 'Enter' || event.key === 'F2') edit(target);
    else if (event.key === 'Delete' || event.key === 'Backspace') remove(target, true);
    else if (event.key.startsWith('Arrow')) step(target, event.key);
    else return;
    event.preventDefault();
  });

  return {
    show,
    /** What is in a column now, for the demo's answers about the note. */
    texts: (column: Column) => (shown ? [...lanes[column].children] : order[column]).map(textOf),
  };
}
