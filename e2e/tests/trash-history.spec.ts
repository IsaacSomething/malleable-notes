import { test, expect } from '../support/fixtures';
import type { Page } from '@playwright/test';
import type { App } from '../support/app';

// The Trash and the note history: the core keeps what the interface deletes or overwrites, and only
// the app's own screens bring it back or remove it for good.

async function seed(app: App, ui: Page, title: string, body: string): Promise<string> {
  const id = await ui.evaluate(
    async ([title, body]) => (await (window as any).notesApi.upsert({ kind: 'note', title, body })).id as string,
    [title, body] as const,
  );
  await app.reloadUi();
  return id;
}

const backToNotes = async (app: App, page: Page) => {
  await page.getByRole('button', { name: 'Back to my notes' }).click();
  await app.notesReady();
};

test.describe('Trash and note history', () => {
  test('a deleted note waits in the Trash and comes back from it', async ({ app, ui }) => {
    await seed(app, ui, 'Garage code', 'on the shelf by the door');
    await ui.locator('.note-row', { hasText: 'Garage code' }).click();
    const del = ui.locator('.toolbar-actions .danger');
    await del.click();
    await del.click();
    await expect(ui.locator('.list-empty')).toHaveText('No notes yet');

    await app.menu('file.trash');
    await expect(ui.locator('h1')).toHaveText('Trash');
    await expect(ui.locator('.panel .title')).toHaveText('Garage code');
    await ui.getByRole('button', { name: 'Restore' }).click();
    await expect(ui.getByText('The Trash is empty.')).toBeVisible();

    await backToNotes(app, ui);
    await expect(ui.locator('.note-row .row-title')).toHaveText(['Garage code']);
  });

  test('removing for good takes a second, separate click', async ({ app, ui }) => {
    const id = await seed(app, ui, 'Old list', 'nothing of use');
    await app.invoke('items_delete', { id });
    await app.menu('file.trash');

    const forever = ui.locator('.panel .danger');
    await forever.dblclick(); // one click, as far as it is concerned
    await expect(forever).toHaveText('Click again');
    await expect(ui.locator('.panel .title')).toHaveText('Old list');
    await ui.waitForTimeout(800);
    await forever.click();
    await expect(ui.getByText('The Trash is empty.')).toBeVisible();
  });

  test('History shows what a note held before it was overwritten, and brings it back', async ({ app, ui }) => {
    await seed(app, ui, 'Speech', 'Friends, thank you all for coming tonight.');
    await ui.locator('.note-row', { hasText: 'Speech' }).click();
    await ui.locator('.body-input > div').fill('');
    await expect(ui.locator('.save-state')).toHaveText('Saved');

    await ui.locator('.toolbar-actions').getByRole('button', { name: 'History' }).click();
    await expect(ui.locator('h1')).toHaveText('Speech');
    await expect(ui.locator('.version-text')).toContainText('thank you all for coming');
    const restore = ui.getByRole('button', { name: 'Restore' });
    await restore.dblclick(); // one click, as far as it is concerned
    await expect(restore).toHaveText('Click again to restore');
    await expect(ui.locator('.version-text')).toHaveCount(1); // nothing restored yet
    await ui.waitForTimeout(800);
    await restore.click();
    await expect(ui.locator('.version-text')).toHaveCount(2); // what was replaced is kept too

    await backToNotes(app, ui);
    await expect(ui.locator('.body-input')).toHaveJSProperty('value', 'Friends, thank you all for coming tonight.');

    // The same screen from the menu starts with the list of notes.
    await app.menu('file.history');
    await ui.locator('.tile', { hasText: 'Speech' }).click();
    // Newest first: what the restore replaced (the emptied note), then the original.
    await expect(ui.locator('.version-text')).toHaveText([/^Speech\s*$/, /thank you all for coming/]);
  });

  test('the interface can neither read, restore nor empty the Trash', async ({ app, ui }) => {
    const id = await seed(app, ui, 'Kept', 'whatever the interface does');
    await app.invoke('items_delete', { id });
    for (const op of ['trash', 'trash_restore', 'trash_delete', 'trash_empty', 'note_versions', 'note_restore']) {
      await expect(app.invoke('setup_call', { op, args: { key: 1, id } })).rejects.toThrow(/setup screen/);
    }
    await app.menu('file.trash');
    await expect(ui.locator('.panel .title')).toHaveText('Kept');
  });
});
