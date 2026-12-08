import { test, expect } from '../support/fixtures';
import type { Page } from '@playwright/test';

/** Add notes straight through the data API, then reload so the list shows them. */
async function seed(app: import('../support/app').App, ui: Page, notes: Array<[string, string]>) {
  await ui.evaluate(async (notes) => {
    for (const [title, body] of notes) {
      await (window as any).notesApi.upsert({ kind: 'note', title, body });
      await new Promise((r) => setTimeout(r, 15)); // distinct "last edited" times
    }
  }, notes);
  await app.reloadUi();
}

test.describe('Notes', () => {
  test('opens on the default notes UI with an empty list', async ({ ui }) => {
    await expect(ui.locator('.list-empty')).toHaveText('No notes yet');
    await expect(ui.locator('.empty-state')).toContainText('Select a note');
    await expect(ui.locator('.statusbar')).toContainText('No AI connected');
    await expect(ui.locator('.statusbar')).toContainText('0 notes');
  });

  test('a new note is saved as you type and is still there after a reload', async ({ app, ui }) => {
    await ui.getByRole('button', { name: 'New note', exact: true }).click();
    await ui.locator('.title-input').fill('Shopping list');
    await ui.locator('.body-input > div').fill('milk eggs bread');
    // The list shows what was saved, so these only pass once the save went through.
    await expect(ui.locator('.note-row .row-title')).toHaveText(['Shopping list']);
    await expect(ui.locator('.note-row .row-snippet')).toContainText('milk eggs bread');
    await expect(ui.locator('.save-state')).toHaveText('Saved');
    await expect(ui.locator('.statusbar')).toContainText('3 words');
    await expect(ui.locator('.statusbar')).toContainText('1 note');

    await app.reloadUi();
    await expect(ui.locator('.note-row .row-title')).toHaveText(['Shopping list']);
    await expect(ui.locator('.body-input')).toHaveJSProperty('value', 'milk eggs bread');
  });

  test('Ctrl+N starts a new note with the title ready to type', async ({ ui }) => {
    await ui.keyboard.press('Control+n');
    await expect(ui.locator('.title-input')).toBeFocused();
    await ui.keyboard.type('Typed straight away');
    await expect(ui.locator('.note-row .row-title')).toHaveText(['Typed straight away']);
  });

  test('search narrows the list to matching notes, and Escape clears it', async ({ app, ui }) => {
    await seed(app, ui, [
      ['Apples', 'A red fruit'],
      ['Carrots', 'An orange vegetable'],
      ['Bananas', 'A yellow fruit'],
    ]);
    await expect(ui.locator('.note-row')).toHaveCount(3);
    const search = ui.getByPlaceholder('Search');
    await search.fill('fruit');
    await expect(ui.locator('.note-row')).toHaveCount(2);
    await expect(ui.locator('.note-list')).not.toContainText('Carrots');
    await search.press('Escape');
    await expect(ui.locator('.note-row')).toHaveCount(3);
    await search.fill('nothing like this');
    await expect(ui.locator('.list-empty')).toHaveText('No matching notes');
  });

  test('pinning puts a note at the top of the list', async ({ app, ui }) => {
    await seed(app, ui, [
      ['Older note', 'written first'],
      ['Newer note', 'written second'],
    ]);
    await expect(ui.locator('.note-row .row-title').first()).toHaveText('Newer note');
    await ui.locator('.note-row', { hasText: 'Older note' }).click();
    await ui.locator('.toolbar-actions').getByRole('button', { name: 'Pin' }).click();
    await expect(ui.locator('.note-row .row-title').first()).toHaveText('Older note');
    await expect(ui.locator('.note-row', { hasText: 'Older note' }).locator('.pin')).toBeVisible();
    await expect(ui.locator('.toolbar-actions').getByRole('button', { name: 'Unpin' })).toBeVisible();
  });

  test('archiving moves a note to the Archive tab, and Restore brings it back', async ({ app, ui }) => {
    await seed(app, ui, [['Old idea', 'maybe later']]);
    await ui.locator('.note-row', { hasText: 'Old idea' }).click();
    await ui.locator('.toolbar-actions').getByRole('button', { name: 'Archive' }).click();
    await expect(ui.locator('.list-empty')).toHaveText('No notes yet');

    await ui.locator('.tabs').getByRole('button', { name: 'Archive' }).click();
    await expect(ui.locator('.note-row .row-title')).toHaveText(['Old idea']);
    await expect(ui.locator('.statusbar')).toContainText('1 archived');
    await ui.locator('.note-row', { hasText: 'Old idea' }).click();
    await ui.locator('.toolbar-actions').getByRole('button', { name: 'Restore' }).click();
    await expect(ui.locator('.list-empty')).toHaveText('Nothing archived');

    await ui.locator('.tabs').getByRole('button', { name: 'Notes' }).click();
    await expect(ui.locator('.note-row .row-title')).toHaveText(['Old idea']);
  });

  test('deleting asks for a second click', async ({ app, ui }) => {
    await seed(app, ui, [['Temporary', 'delete me']]);
    await ui.locator('.note-row', { hasText: 'Temporary' }).click();
    const del = ui.locator('.toolbar-actions .danger');
    await del.click();
    await expect(del).toHaveText('Click again to delete');
    await expect(ui.locator('.note-row')).toHaveCount(1);
    await del.click();
    await expect(ui.locator('.list-empty')).toHaveText('No notes yet');
  });
});
