// File, Import Notes…: Markdown and text files, and an export of the app brought into another copy.
// A test can't click in the system's "choose a folder" dialog, so debug builds take the choice from
// MALLEABLE_NOTES_IMPORT_FROM instead.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test, expect } from '@playwright/test';
import { App } from '../support/app';

let source: string;
let app: App | undefined;

test.beforeEach(() => {
  source = fs.mkdtempSync(path.join(os.tmpdir(), 'mn-import-'));
});

test.afterEach(async () => {
  await app?.close();
  app = undefined;
  fs.rmSync(source, { recursive: true, force: true });
});

const launch = async () => (app = await App.launch({ env: { MALLEABLE_NOTES_IMPORT_FROM: source } }));

async function openImport(app: App) {
  const page = app.main();
  await app.menu('file.import');
  await expect(page.locator('h1')).toHaveText('Import notes');
  await page.getByRole('button', { name: 'Choose a folder…' }).click();
  return page;
}

test('a folder of Markdown and text files becomes notes, once', async () => {
  fs.writeFileSync(path.join(source, 'Garden.md'), '# Garden plan\r\n\r\nPlant the garlic.\r\n');
  fs.mkdirSync(path.join(source, 'old'));
  fs.writeFileSync(path.join(source, 'old', 'Shopping.txt'), 'milk and eggs');
  fs.writeFileSync(path.join(source, 'blank.md'), '');
  // The notes keep the files' own dates, so the newer file is listed first.
  fs.utimesSync(path.join(source, 'Garden.md'), new Date('2024-05-01'), new Date('2024-05-01'));
  fs.utimesSync(path.join(source, 'old', 'Shopping.txt'), new Date('2020-05-01'), new Date('2020-05-01'));
  const app = await launch();

  let page = await openImport(app);
  await expect(page.getByText('2 notes to add.')).toBeVisible();
  await expect(page.getByText('blank.md: empty')).toBeVisible();
  await page.getByRole('button', { name: 'Import 2 notes' }).click();
  await expect(page.getByRole('status')).toHaveText('Added 2 notes.');
  await page.getByRole('button', { name: 'Back to my notes' }).click();
  await app.notesReady();
  await expect(page.locator('.note-row .row-title')).toHaveText(['Garden plan', 'Shopping']);

  page = await openImport(app);
  await expect(page.getByText('2 notes are here already and will be left alone.')).toBeVisible();
  await expect(page.getByText('There is nothing to add.')).toBeVisible();
  await expect(page.getByRole('button', { name: /^Import/ })).toHaveCount(0);
});

test('an export comes into a fresh copy of the app, pictures and all', async () => {
  // The first copy: a note with a picture, exported.
  const first = await launch();
  await first.main().evaluate(async () => {
    const api = (window as any).notesApi;
    const note = await api.upsert({ title: 'Trip' });
    const canvas = document.createElement('canvas');
    canvas.width = 120;
    canvas.height = 80;
    canvas.getContext('2d')!.fillRect(0, 0, 60, 40);
    const blob = await new Promise<Blob>((done) => canvas.toBlob((b) => done(b!), 'image/png'));
    const file = await api.attach(note.id, new File([blob], 'sea.png', { type: 'image/png' }));
    await api.upsert({ id: note.id, body: `The sea:\n![sea](${file.ref})` });
  });
  const page = first.main();
  await first.menu('file.start_over'); // that screen exports without opening a folder window
  await page.getByRole('button', { name: 'Export my notes' }).click();
  await expect(page.getByRole('status')).toContainText('Exported 1 item to ');
  const exports = path.join(first.home, 'exports');
  fs.cpSync(path.join(exports, fs.readdirSync(exports)[0]), source, { recursive: true });
  await first.close();

  // The second starts with no notes.
  const second = await launch();
  const ui = await openImport(second);
  await expect(ui.getByText('1 note to add.')).toBeVisible();
  await expect(ui.getByText('1 attached file to add.')).toBeVisible();
  await ui.getByRole('button', { name: 'Import 1 note' }).click();
  await expect(ui.getByRole('status')).toHaveText('Added 1 note and 1 attached file.');
  await ui.getByRole('button', { name: 'Back to my notes' }).click();
  await second.notesReady();

  await ui.locator('.note-row', { hasText: 'Trip' }).click();
  await expect.poll(() => ui.locator('.body-input img').evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(120);
});

test('the interface can open the screen but neither choose nor add anything', async () => {
  fs.writeFileSync(path.join(source, 'a.md'), 'text');
  const app = await launch();
  for (const op of ['import_pick', 'import_run']) {
    await expect(app.invoke('setup_call', { op, args: { files: false } })).rejects.toThrow(/setup screen/);
  }
});
