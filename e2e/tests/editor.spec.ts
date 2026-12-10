// The note's text box (core/note-text.js): it draws pictures where the text refers to them, so it is
// not a <textarea>. What matters is that the note's text stays exactly what was typed.
import fs from 'node:fs';
import { test, expect } from '../support/fixtures';
import type { App } from '../support/app';
import type { Page } from '@playwright/test';

// A reference to a picture that need not exist: the box draws it all the same.
const PIC = '![pic](attachment:0123456789abcdef)';

const host = (ui: Page) => ui.locator('.body-input');
const box = (ui: Page) => ui.locator('.body-input > div');
const text = (ui: Page) => host(ui).evaluate((el: any) => el.value as string);
const reads = (ui: Page, value: string) => expect.poll(() => text(ui)).toBe(value);

async function newNote(ui: Page, title: string) {
  await ui.getByRole('button', { name: 'New note', exact: true }).or(ui.getByTitle('New note (Ctrl+N)')).first().click();
  await expect(ui.locator('.title-input')).toBeFocused();
  await ui.keyboard.type(title);
  await box(ui).click();
}

async function seed(app: App, ui: Page, notes: Array<[string, string]>) {
  await ui.evaluate(async (notes) => {
    for (const [title, body] of notes) await (window as any).notesApi.upsert({ kind: 'note', title, body });
  }, notes);
  await app.reloadUi();
}

const open = (ui: Page, title: string) => ui.locator('.row-title', { hasText: title }).click();

const copyToClipboard = (ui: Page, value: string) =>
  ui.evaluate((value) => {
    const hold = document.body.appendChild(document.createElement('textarea'));
    hold.value = value;
    hold.select();
    document.execCommand('copy');
    hold.remove();
    (document.querySelector('.body-input') as HTMLElement).focus();
  }, value);

test.describe('The note text box', () => {
  test('keeps line breaks exactly as typed and deleted', async ({ ui }) => {
    await newNote(ui, 'Typing');
    const press = (key: string) => ui.keyboard.press(key);
    await ui.keyboard.type('ab');
    await reads(ui, 'ab');
    await press('Enter');
    await reads(ui, 'ab\n');
    await press('Enter');
    await reads(ui, 'ab\n\n');
    await ui.keyboard.type('c');
    await reads(ui, 'ab\n\nc');
    for (const left of ['ab\n\n', 'ab\n', 'ab', 'a', '']) {
      await press('Backspace');
      await reads(ui, left);
    }
    await expect(host(ui)).toHaveClass(/empty/); // the placeholder shows again
    await press('Enter');
    await reads(ui, '\n');
    await ui.keyboard.type('x  y ');
    await reads(ui, '\nx  y ');
    await press('Home');
    await press('Shift+Enter');
    await reads(ui, '\n\nx  y ');
    await press('Control+a');
    await press('Delete');
    await reads(ui, '');
    await expect(ui.locator('.save-state')).toHaveText('Saved');
  });

  test('opening notes changes nothing, whatever they hold', async ({ app, ui }) => {
    const bodies = ['', 'a', 'a\n', 'a\n\n', '\n\na', PIC, `${PIC}\n`, `x\n${PIC}\ny`, `${PIC}${PIC}`, '  <b>& \t ü  '];
    await seed(app, ui, bodies.map((body, i) => [`note ${i}.`, body]));
    for (const [i, body] of bodies.entries()) {
      await open(ui, `note ${i}.`);
      await reads(ui, body);
      // Typing at the end and taking it back leaves it as it was.
      await box(ui).focus();
      await host(ui).evaluate((el: any) => el.setSelectionRange(el.value.length, el.value.length));
      await ui.keyboard.type('Q');
      await reads(ui, `${body}Q`);
      await ui.keyboard.press('Backspace');
      await reads(ui, body);
      await expect(ui.locator('.save-state')).toHaveText('Saved');
    }
    const saved: Array<{ title: string; body: string }> = await ui.evaluate(() => (window as any).notesApi.list({}));
    for (const [i, body] of bodies.entries()) expect(saved.find((n) => n.title === `note ${i}.`)!.body).toBe(body);
  });

  test('pasted lines, copied pictures and undo', async ({ ui }) => {
    await newNote(ui, 'Pasting');
    await ui.keyboard.type('start end');
    for (let i = 0; i < 3; i++) await ui.keyboard.press('ArrowLeft');
    await copyToClipboard(ui, 'one\r\n\r\ntwo\n');
    await ui.keyboard.press('Control+v');
    await reads(ui, 'start one\n\ntwo\nend');

    await ui.keyboard.press('Control+a');
    await ui.keyboard.press('Delete');
    await copyToClipboard(ui, `above\n${PIC}\nbelow`);
    await ui.keyboard.press('Control+v');
    await reads(ui, `above\n${PIC}\nbelow`);
    await expect(box(ui).locator('img')).toHaveCount(1);
    await ui.keyboard.type('!'); // the cursor stayed at the end
    await reads(ui, `above\n${PIC}\nbelow!`);

    // Backspace takes a picture out like a letter, and Ctrl+Z puts it back.
    await host(ui).evaluate((el: any, at) => el.setSelectionRange(at, at), `above\n${PIC}`.length);
    await ui.keyboard.press('Backspace');
    await reads(ui, 'above\n\nbelow!');
    await ui.keyboard.press('Control+z');
    await reads(ui, `above\n${PIC}\nbelow!`);

    // Copying a selection takes the picture along.
    await ui.keyboard.press('Control+a');
    await ui.keyboard.press('Control+x');
    await reads(ui, '');
    await ui.keyboard.press('Control+v');
    await reads(ui, `above\n${PIC}\nbelow!`);
    await expect(box(ui).locator('img')).toHaveCount(1);
  });

  test('a picture pasted halfway down a long note leaves the page where it was', async ({ app, ui }) => {
    const lines = Array.from({ length: 300 }, (_, i) => `line ${i + 1} of a long note`);
    await seed(app, ui, [['Long.', lines.join('\n')]]);
    await open(ui, 'Long.');
    await reads(ui, lines.join('\n'));
    const scroll = () => host(ui).evaluate((el) => el.scrollTop);
    // Put the cursor on a line in the middle and scroll it to the top of the box.
    const at = lines.slice(0, 150).join('\n').length;
    await box(ui).focus();
    await host(ui).evaluate((el: any, at) => {
      el.setSelectionRange(at, at);
      el.scrollTop = 150 * 28 - 100;
    }, at);
    const before = await scroll();
    expect(before).toBeGreaterThan(3000);

    await ui.evaluate(async () => {
      const canvas = document.createElement('canvas');
      canvas.width = 120;
      canvas.height = 80;
      canvas.getContext('2d')!.fillRect(0, 0, 120, 80);
      const blob = await new Promise<Blob>((done) => canvas.toBlob((b) => done(b!), 'image/png'));
      const data = new DataTransfer();
      data.items.add(new File([blob], 'shot.png', { type: 'image/png' }));
      document
        .querySelector('.body-input > div')!
        .dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }));
    });
    await expect(box(ui).locator('img')).toHaveCount(1);
    await expect.poll(() => text(ui)).toMatch(/\n!\[shot\]\(attachment:[0-9a-f]{32}\)\n/);
    // The page may move to show the picture, never back to the top.
    await expect.poll(scroll).toBeGreaterThan(before - 50);
    await expect.poll(scroll).toBeLessThan(before + 600);
  });

  test('undo never brings one note into another', async ({ app, ui }) => {
    await seed(app, ui, [['first.', 'same text'], ['second.', 'same text'], ['third.', 'other']]);
    await open(ui, 'first.');
    await box(ui).focus();
    await ui.keyboard.press('Control+a');
    await ui.keyboard.press('Delete');
    await ui.keyboard.type('same text'); // as the second note reads
    for (const title of ['second.', 'third.']) {
      await open(ui, title);
      await box(ui).click();
      const before = await text(ui);
      for (let i = 0; i < 6; i++) await ui.keyboard.press('Control+z');
      await reads(ui, before);
      await ui.keyboard.press('Control+y');
      await reads(ui, before);
    }
  });

  test('a picture dragged in from outside lands at the cursor and opens on double-click', async ({ app, ui }) => {
    await newNote(ui, 'Dragging');
    await ui.keyboard.type('before');
    await ui.keyboard.press('Enter');
    await ui.keyboard.type('after');
    await host(ui).evaluate((el: any) => el.setSelectionRange(6, 6));
    // A drag as the web view sees one from the desktop: a real file, default action included.
    const file = test.info().outputPath('Screen shot.png');
    fs.writeFileSync(file, Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEUlEQVR4nGNkwA4YcQvhBgAAyAAJjV7MwQAAAABJRU5ErkJggg==', 'base64'));
    const spot = (await box(ui).boundingBox())!;
    const cdp = await app.context.newCDPSession(ui);
    const data = { items: [], files: [file], dragOperationsMask: 1 };
    for (const type of ['dragEnter', 'dragOver', 'drop'] as const) {
      await cdp.send('Input.dispatchDragEvent', { type, x: spot.x + 40, y: spot.y + 10, data });
    }
    await expect(box(ui).locator('img')).toHaveCount(1);
    await expect.poll(() => text(ui)).toMatch(/^before\n!\[Screen shot\]\(attachment:[0-9a-f]{32}\)\nafter$/);
    await ui.keyboard.type('and ');
    await expect.poll(() => text(ui)).toMatch(/\)\nand after$/);

    await box(ui).locator('img').dblclick();
    await expect.poll(() => app.context.pages().filter((p) => p.url().includes('/link.html')).length).toBe(1);
    const card = app.context.pages().find((p) => p.url().includes('/link.html'))!;
    await expect(card.locator('#site')).toHaveText('Screen shot.png');
    await card.getByRole('button', { name: 'Cancel' }).click();
  });

  test('the note stays on screen beside the AI panel in a narrow window', async ({ app, ui }) => {
    await newNote(ui, 'Narrow');
    await app.openPanel();
    // Half of a 1536px screen. Wider than 720px, where the stylesheet's own narrow rules start.
    await ui.setViewportSize({ width: 768, height: 600 });
    const spill = () =>
      ui.evaluate(() =>
        Math.max(
          ...[...document.querySelectorAll('.editor-inner, .title-input, .toolbar-actions button')].map(
            (el) => el.getBoundingClientRect().right - window.innerWidth,
          ),
        ),
      );
    await expect.poll(spill).toBeLessThanOrEqual(0);
  });

  test('the cursor is where it was after the interface reloads', async ({ app, ui }) => {
    await newNote(ui, 'Reload');
    await ui.keyboard.type('hello world');
    for (let i = 0; i < 5; i++) await ui.keyboard.press('ArrowLeft');
    await expect(ui.locator('.save-state')).toHaveText('Saved');
    await app.reloadUi();
    await expect(box(ui)).toBeFocused();
    await ui.keyboard.type('big ');
    await reads(ui, 'hello big world');
  });
});
