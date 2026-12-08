// Nothing typed may be lost: not to a save that fails, a reload, a screen or closing the app.
import { spawnSync } from 'node:child_process';
import { DatabaseSync } from 'node:sqlite';
import path from 'node:path';
import type { Page } from '@playwright/test';
import { test, expect } from '../support/fixtures';
import type { App } from '../support/app';

/** The notes as the database file has them, whatever the app is showing (or whether it is running). */
function stored(app: App): Array<{ title: string; body: string }> {
  const db = new DatabaseSync(path.join(app.home, 'notes.db'), { readOnly: true });
  try {
    return db.prepare('SELECT title, body FROM items ORDER BY created_at').all() as any;
  } finally {
    db.close();
  }
}

/** Make every change to a saved note fail, as a full disk would. Returns what ends that. */
function failSaves(app: App): () => void {
  const run = (sql: string) => {
    const db = new DatabaseSync(path.join(app.home, 'notes.db'));
    db.exec(sql);
    db.close();
  };
  run("CREATE TRIGGER test_full BEFORE UPDATE ON items BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END");
  return () => run('DROP TRIGGER test_full');
}

const body = (ui: Page) => ui.locator('.body-input > div');
const row = (ui: Page, title: string) => ui.locator('.note-row', { hasText: title });

async function newNote(ui: Page, title: string) {
  const before = await ui.locator('.note-row').count();
  await ui.keyboard.press('Control+n');
  await expect(ui.locator('.note-row')).toHaveCount(before + 1);
  await expect(ui.locator('.title-input')).toBeFocused();
  await ui.locator('.title-input').fill(title);
  await expect(ui.locator('.save-state')).toHaveText('Saved');
}

test.describe('A save that fails', () => {
  test('keeps the note open with its text until it can be saved', async ({ app, ui }) => {
    await newNote(ui, 'Other');
    await newNote(ui, 'Mine');
    const mend = failSaves(app);

    await body(ui).fill('words that must not be lost');
    await expect(ui.locator('.save-state')).toContainText('Not saved');
    await expect(ui.locator('.save-state')).toContainText('disk is full');

    // Another note, a new one, this one's own row: none of them takes the text away.
    await row(ui, 'Other').click();
    await expect(ui.locator('.save-state')).toContainText('stays open');
    await expect(ui.locator('.title-input')).toHaveValue('Mine');
    await row(ui, 'Mine').click();
    await ui.keyboard.press('Control+n');
    await ui.getByRole('button', { name: 'History' }).click();
    await expect(ui.locator('.note-row')).toHaveCount(2);
    await expect(ui.locator('.title-input')).toHaveValue('Mine');
    await expect(ui.locator('.body-input')).toHaveJSProperty('value', 'words that must not be lost');
    await expect(ui).toHaveURL(/ui\.localhost/);

    mend();
    await expect(ui.locator('.save-state')).toHaveText('Saved');
    expect(stored(app).map((n) => n.body)).toContain('words that must not be lost');
    await row(ui, 'Other').click();
    await expect(ui.locator('.title-input')).toHaveValue('Other');
  });

  test('is not caused by a title that is too long: the box stops at the limit', async ({ app, ui }) => {
    await newNote(ui, 'Short');
    await ui.locator('.title-input').focus();
    await ui.keyboard.press('Control+a');
    await ui.keyboard.insertText('x'.repeat(2500));
    await expect(ui.locator('.save-state')).toHaveText('Saved');
    expect(stored(app)[0].title).toBe('x'.repeat(2000));
  });
});

test.describe('Words not saved yet', () => {
  const words = 'the last words typed';
  const bodies = (app: App) => stored(app).map((n) => n.body);
  const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
  const exited = (app: App) => expect.poll(() => app.proc.exitCode, { timeout: 15_000, message: 'the app to close' }).not.toBeNull();

  /** Type, and leave at once: well inside the pause the editor waits for before saving. */
  async function typeThen(ui: Page, leave: () => unknown) {
    await newNote(ui, 'Draft');
    await body(ui).fill(words);
    await leave();
  }

  test('typing without a pause is still saved every couple of seconds', async ({ app, ui }) => {
    await newNote(ui, 'Draft');
    await body(ui).focus();
    const typing = ui.keyboard.type('more words '.repeat(7), { delay: 100 }); // never a 400 ms pause
    await sleep(4_000);
    expect(bodies(app)[0]).toContain('more words');
    await typing;
    await expect(ui.locator('.save-state')).toHaveText('Saved');
    expect(bodies(app)).toEqual(['more words '.repeat(7)]);
  });

  test('survive a reload of the interface', async ({ app, ui }) => {
    await typeThen(ui, () => app.reloadUi());
    await expect(ui.locator('.body-input')).toHaveJSProperty('value', words);
    expect(bodies(app)).toEqual([words]);
  });

  test("survive one of the app's own screens taking over", async ({ app, ui }) => {
    await typeThen(ui, () => app.menu('help.ideas'));
    await expect(ui).toHaveURL(/onboarding\.html/);
    await expect.poll(() => bodies(app)).toEqual([words]);
  });

  test('survive Quit', async ({ app, ui }) => {
    await typeThen(ui, () => app.menu('file.quit'));
    await exited(app);
    expect(bodies(app)).toEqual([words]);
  });

  test("survive the title bar's close button", async ({ app, ui }) => {
    await typeThen(ui, () => app.invoke('window_control', { action: 'close' }).catch(() => {}));
    await exited(app);
    expect(bodies(app)).toEqual([words]);
  });

  test('survive closing the window from outside, as Alt+F4 does', async ({ app, ui }) => {
    // Without /F, taskkill asks the window to close (WM_CLOSE), which is what Alt+F4 sends.
    await typeThen(ui, () => spawnSync('taskkill', ['/pid', String(app.proc.pid)]));
    await exited(app);
    expect(bodies(app)).toEqual([words]);
  });

  test('survive closing under an interface that only saves after a pause', async ({ app, ui }) => {
    // An interface written before this one, or by an AI: a 400 ms timer and nothing on the way out.
    await ui.evaluate(() => {
      setTimeout(() => (window as any).notesApi.upsert({ kind: 'note', title: 'From a timer', body: 'saved late' }), 400);
    });
    await app.invoke('window_control', { action: 'close' }).catch(() => {});
    await exited(app);
    expect(bodies(app)).toEqual(['saved late']);
  });
});
