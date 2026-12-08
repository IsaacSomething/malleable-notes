// Ctrl+Shift+Z undoes the last change to the interface. What it takes away must still be listed.
import fs from 'node:fs';
import { test, expect } from '../support/fixtures';
import type { App } from '../support/app';

const versions = async (app: App) => (await app.invoke<unknown[]>('ui_history')).length;

/** Change the interface by hand, and wait until that is a version and the page shows it. */
async function rename(app: App, title: string) {
  const before = await versions(app);
  const file = app.uiFile('index.html');
  fs.writeFileSync(file, fs.readFileSync(file, 'utf8').replace(/<title>.*<\/title>/, `<title>${title}</title>`));
  await expect.poll(() => versions(app)).toBe(before + 1);
  await expect(app.main()).toHaveTitle(title);
  await app.notesReady();
}

test.describe('Undoing a change to the interface', () => {
  test('keeps what it took away under View All Changes, to be brought back', async ({ app, ui }) => {
    await rename(app, 'Second');
    await ui.keyboard.press('Control+Shift+Z');
    await expect(ui).toHaveTitle('Notes');
    await app.notesReady();

    await app.menu('ui.history_all');
    await expect(ui.getByRole('heading', { name: 'All changes' })).toBeVisible();
    const rows = ui.locator('.panel');
    await expect(rows).toHaveCount(2);
    const undone = rows.filter({ hasText: 'undone' });
    await expect(undone).toContainText('Edited by hand');
    await expect(rows.filter({ hasText: 'current' })).toContainText('Initial baseline UI');

    await undone.getByRole('button', { name: 'Restore' }).click();
    await expect(rows.filter({ hasText: 'current' })).toContainText('Restored');
    await ui.getByRole('button', { name: 'Back to my notes' }).click();
    await expect(ui).toHaveTitle('Second');
  });

  test('happens once for one press, however long the key is held', async ({ app, ui }) => {
    await rename(app, 'Second');
    await rename(app, 'Third');
    await ui.keyboard.down('Control');
    await ui.keyboard.down('Shift');
    await ui.keyboard.down('Z');
    await expect(ui).toHaveTitle('Second');
    await app.notesReady();
    // The key repeating, as it does while held, further apart than the core's own throttle.
    for (let i = 0; i < 3; i++) {
      await new Promise((r) => setTimeout(r, 600));
      await ui.keyboard.down('Z');
    }
    await ui.keyboard.up('Z');
    await ui.keyboard.up('Shift');
    await ui.keyboard.up('Control');
    await new Promise((r) => setTimeout(r, 600));
    await expect(ui).toHaveTitle('Second');
  });
});
