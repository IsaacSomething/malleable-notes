// Nothing typed may be lost: not to a save that fails, a reload, a screen or closing the app.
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
