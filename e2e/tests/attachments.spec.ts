// Attached files: pasted or dropped in the editor, shown in the note, kept through the Trash,
// and opened only through the app's own card. "Open file" is never clicked here: it would start
// another program.
import fs from 'node:fs';
import path from 'node:path';
import { test, expect } from '../support/fixtures';
import type { App } from '../support/app';
import type { Page } from '@playwright/test';

const cards = (app: App) => app.context.pages().filter((p) => p.url().includes('/link.html'));

async function card(app: App): Promise<Page> {
  await expect.poll(() => cards(app).length, { message: 'the card to appear' }).toBe(1);
  const page = cards(app)[0];
  await page.waitForLoadState('domcontentloaded');
  return page;
}

const newNote = async (ui: Page, title: string) => {
  await ui.getByRole('button', { name: 'New note', exact: true }).click();
  await ui.locator('.title-input').fill(title);
};

/** Paste or drop a small picture on the editor, as a user would. */
const give = (ui: Page, how: 'paste' | 'drop', name: string) =>
  ui.evaluate(
    async ([how, name]) => {
      const canvas = document.createElement('canvas');
      canvas.width = 120;
      canvas.height = 80;
      const ctx = canvas.getContext('2d')!;
      ctx.fillStyle = '#3b82f6';
      ctx.fillRect(0, 0, 120, 80);
      const blob = await new Promise<Blob>((done) => canvas.toBlob((b) => done(b!), 'image/png'));
      const data = new DataTransfer();
      data.items.add(new File([blob], name, { type: 'image/png' }));
      const box = document.querySelector('.body-input > div')!;
      box.dispatchEvent(
        how === 'paste'
          ? new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true })
          : new DragEvent('drop', { dataTransfer: data, bubbles: true, cancelable: true }),
      );
    },
    [how, name] as const,
  );

/**
 * Drop real files on the editor through the web view's own drag handling, as a drag from Explorer
 * does. With no button to pick a file, this is how one that is not a picture gets in.
 */
async function dropFromDisk(app: App, ui: Page, files: Record<string, string>) {
  const folder = path.join(app.home, 'to-drop');
  fs.mkdirSync(folder, { recursive: true });
  const paths = Object.entries(files).map(([name, content]) => {
    fs.writeFileSync(path.join(folder, name), content);
    return path.join(folder, name);
  });
  const box = (await ui.locator('.body-input').boundingBox())!;
  const cdp = await app.context.newCDPSession(ui);
  const data = { items: [], files: paths, dragOperationsMask: 1 };
  for (const type of ['dragEnter', 'dragOver', 'drop'] as const) {
    await cdp.send('Input.dispatchDragEvent', { type, x: box.x + 20, y: box.y + 20, data });
  }
  await cdp.detach();
}

const loaded = (ui: Page, selector: string) =>
  expect.poll(() => ui.locator(selector).first().evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(120);

test.describe('Attached files', () => {
  test('a pasted and a dropped picture are kept with the note and shown', async ({ app, ui }) => {
    await newNote(ui, 'Trip');
    await ui.locator('.body-input > div').fill('The harbour');
    await give(ui, 'paste', 'harbour [1].png');
    await expect(ui.locator('.body-input img')).toHaveCount(1);
    await give(ui, 'drop', 'boats.png');
    await expect(ui.locator('.body-input img')).toHaveCount(2);
    await expect
      .poll(() => ui.locator('.body-input').evaluate((box: any) => box.value))
      .toMatch(/^The harbour\n!\[harbour 1\]\(attachment:[0-9a-f]{32}\)\n!\[boats\]\(attachment:[0-9a-f]{32}\)\n$/);
    await expect(ui.locator('.save-state')).toHaveText('Saved');
    await loaded(ui, '.body-input img');
    await expect(ui.locator('.attached button')).toHaveCount(0); // pictures are in the text, not listed under it
    await expect(ui.locator('.note-row .row-snippet')).toHaveText('The harbour harbour 1 boats');

    // The same picture twice is one file on disk.
    expect(fs.readdirSync(path.join(app.home, 'attachments'))).toHaveLength(1);
  });

  test('a file dropped from disk is listed by name and opening it asks first', async ({ app, ui }) => {
    await newNote(ui, 'Papers');
    await expect(ui.locator('.toolbar-actions button')).toHaveText(['History', 'Delete']);
    await dropFromDisk(app, ui, { 'Report.pdf': '%PDF-1.4 test', 'setup.exe': 'MZ' });
    await expect(ui.locator('.attached button')).toHaveText(['Report.pdf', 'setup.exe']);

    await ui.locator('.attached button', { hasText: 'Report.pdf' }).click();
    let ask = await card(app);
    await expect(ask.locator('#title')).toHaveText('Open this file?');
    await expect(ask.locator('#site')).toHaveText('Report.pdf');
    await expect(ask.locator('#address')).toHaveText('PDF file, 13 bytes');
    await ask.getByRole('button', { name: 'Cancel' }).click();
    await expect.poll(() => cards(app).length).toBe(0);

    // A program is not opened from here, and a link to a file (one an interface drew) asks the same way.
    await ui.waitForTimeout(800); // links.rs ignores a second ask this soon
    await ui.evaluate(() => {
      const [, id] = /\[setup\.exe\]\(attachment:([0-9a-f]+)\)/.exec((document.querySelector('.body-input') as any).value)!;
      const a = document.createElement('a');
      a.id = 'file-link';
      a.href = `/_attachments/${id}`;
      a.textContent = 'setup.exe';
      a.style.cssText = 'position:fixed; right:24px; bottom:60px; z-index:1000';
      document.body.append(a);
    });
    await ui.locator('#file-link').click();
    ask = await card(app);
    await expect(ask.locator('#title')).toHaveText('Show this file in its folder?');
    await expect(ask.locator('#open')).toHaveText('Show in folder');
    await ask.keyboard.press('Escape');
    await expect.poll(() => cards(app).length).toBe(0);
    await expect(ui).toHaveURL(/ui\.localhost\/(index\.html)?$/);
    expect(fs.existsSync(path.join(app.home, 'opened'))).toBe(false);
  });

  test('a file waits in the Trash with its note and is removed with it for good', async ({ app, ui }) => {
    await newNote(ui, 'Receipt');
    await give(ui, 'paste', 'receipt.png');
    await expect(ui.locator('.save-state')).toHaveText('Saved');
    const files = () => fs.readdirSync(path.join(app.home, 'attachments'));
    const del = ui.locator('.toolbar-actions .danger');
    await del.click();
    await del.click();
    await expect(ui.locator('.list-empty')).toHaveText('No notes yet');
    expect(files()).toHaveLength(1);

    await app.menu('file.trash');
    await ui.getByRole('button', { name: 'Restore' }).click();
    await expect(ui.getByText('The Trash is empty.')).toBeVisible();
    await ui.getByRole('button', { name: 'Back to my notes' }).click();
    await app.notesReady();
    await ui.locator('.note-row', { hasText: 'Receipt' }).click();
    await loaded(ui, '.body-input img');

    await del.click();
    await del.click();
    await app.menu('file.trash');
    const forever = ui.locator('.panel .danger');
    await forever.click();
    await ui.waitForTimeout(800);
    await forever.click();
    await expect(ui.getByText('The Trash is empty.')).toBeVisible();
    expect(files()).toHaveLength(0);
  });

  test('an attached page is never run, shown as the app, or removable by the interface', async ({ app, ui }) => {
    const result = await ui.evaluate(async () => {
      const api = (window as any).notesApi;
      const note = await api.upsert({ title: 'x' });
      const page = new Blob(['<script>parent.ran = 1</script>'], { type: 'text/html' });
      const added = await api.attach(note.id, page, '..\\..\\évil.html');
      const served = await fetch(added.url);
      const refused = (cmd: string, args: object) =>
        (window as any).__TAURI_INTERNALS__.invoke(cmd, args).then(() => 'done', () => 'refused');
      return {
        name: added.name,
        listed: (await api.attachments(note.id)).length,
        type: served.headers.get('content-type'),
        text: await served.text(),
        toNowhere: await api.attach('no-such-note', page, 'a.txt').then(() => 'done', () => 'refused'),
        answer: await refused('link_answer', { open: added.id }),
        url: added.url as string,
      };
    });
    expect(result).toMatchObject({
      name: 'évil.html',
      listed: 1,
      type: 'text/plain; charset=utf-8',
      text: '<script>parent.ran = 1</script>',
      toNowhere: 'refused',
      answer: 'refused',
    });
    await ui.evaluate((url) => (location.href = url), result.url);
    await ui.waitForTimeout(1000);
    await expect(ui).toHaveURL(/ui\.localhost\/(index\.html)?$/);
    await app.notesReady();
  });
});
