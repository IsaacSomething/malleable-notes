// File, Restore a Backup…: put a daily copy of the notes back, undo that, and get going again when
// the database is damaged.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test, expect, type Page } from '@playwright/test';
import { App } from '../support/app';

let source: string;
let app: App | undefined;

test.beforeEach(() => {
  source = fs.mkdtempSync(path.join(os.tmpdir(), 'mn-backups-'));
});

test.afterEach(async () => {
  await app?.close();
  app = undefined;
  fs.rmSync(source, { recursive: true, force: true });
});

const today = () => {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
};

const save = (page: Page, note: Record<string, unknown>) =>
  page.evaluate((n) => (window as any).notesApi.upsert(n), note);

const titles = (page: Page) =>
  page.locator('.note-row .row-title').allTextContents().then((all) => all.map((t) => t.trim()).sort());

/** An app that already had these notes when it started, so today's backup holds them. */
async function appWithBackup(): Promise<App> {
  app = await App.launch();
  await save(app.main(), { id: 'a', title: 'Apples' });
  await save(app.main(), { id: 'b', title: 'Bread' });
  for (const name of ['notes.db', 'notes.db-wal']) fs.copyFileSync(path.join(app.home, name), path.join(source, name));
  await app.close();

  app = await App.launch({
    seed: (home) => {
      for (const name of ['notes.db', 'notes.db-wal']) fs.copyFileSync(path.join(source, name), path.join(home, name));
    },
  });
  const backup = path.join(app.home, 'backups', `notes-${today()}.db`);
  await expect.poll(() => fs.existsSync(backup), { message: "today's backup" }).toBe(true);
  return app;
}

/** Click a row's Restore button, and click it again once it asks. */
async function restore(page: Page, row: number) {
  const button = page.locator('.panel button').nth(row);
  await button.click();
  await expect(button).toHaveText('Click again to restore');
  await page.waitForTimeout(900); // a second click in the same moment does not count
  await button.click();
}

test('a backup is put back, and that can be undone', async () => {
  const app = await appWithBackup();
  const page = app.main();
  await save(page, { id: 'a', title: 'Apricots' });
  await page.evaluate(() => (window as any).notesApi.remove('b'));
  await save(page, { id: 'c', title: 'Cheese' });

  await app.menu('file.backups');
  await expect(page.locator('h1')).toHaveText('Restore a backup');
  await expect(page.locator('.panel')).toHaveCount(1);
  await expect(page.locator('.panel')).toContainText(
    '2 notes. Restoring it would bring back 1 note, put 1 note back to how it was and remove 1 note that is not in it.',
  );
  await restore(page, 0);
  await expect(page.getByRole('status')).toContainText('Restored the copy from ');
  await expect(page.getByRole('heading', { name: 'From before a restore' })).toBeVisible();
  await expect(page.locator('.panel').first()).toContainText('2 notes, the same as you have now.');
  await page.getByRole('button', { name: 'Back to my notes' }).click();
  await app.notesReady();
  await expect.poll(() => titles(page)).toEqual(['Apples', 'Bread']);

  // The second row is the copy of what was there just before.
  await app.menu('file.backups');
  await expect(page.locator('.panel')).toHaveCount(2);
  await restore(page, 1);
  await expect(page.getByRole('status')).toContainText('Restored the copy from ');
  await page.getByRole('button', { name: 'Back to my notes' }).click();
  await app.notesReady();
  await expect.poll(() => titles(page)).toEqual(['Apricots', 'Cheese']);
});

test('with a damaged database the app opens on the backups, and one brings the notes back', async () => {
  const first = await appWithBackup();
  fs.copyFileSync(path.join(first.home, 'backups', `notes-${today()}.db`), path.join(source, 'good.db'));
  await first.close();

  app = await App.launch({
    opensSetup: true,
    seed: (home) => {
      fs.writeFileSync(path.join(home, 'notes.db'), 'this is not a database '.repeat(500));
      fs.mkdirSync(path.join(home, 'backups'));
      fs.copyFileSync(path.join(source, 'good.db'), path.join(home, 'backups', 'notes-2026-01-01.db'));
    },
  });
  const page = app.main();
  await expect(page.locator('h1')).toHaveText('Restore a backup');
  await expect(page.getByRole('alert')).toContainText('the database file is damaged');
  expect(fs.readdirSync(path.join(app.home, 'backups')).some((n) => n.startsWith('damaged-'))).toBe(true);

  await restore(page, 0);
  await expect(page.getByRole('status')).toContainText('Restored the copy from ');
  await expect(page.getByRole('alert')).toBeHidden();
  await page.getByRole('button', { name: 'Back to my notes' }).click();
  await app.notesReady();
  await expect.poll(() => titles(page)).toEqual(['Apples', 'Bread']);
});

test('the interface can open the screen but neither list nor restore anything', async () => {
  app = await App.launch();
  for (const op of ['backups', 'backup_restore']) {
    await expect(app.invoke('setup_call', { op, args: { name: `notes-${today()}.db` } })).rejects.toThrow(/setup screen/);
  }
});
