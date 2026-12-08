import fs from 'node:fs';
import path from 'node:path';
import { App } from '../support/app';
import { test, expect } from '../support/fixtures';

// An undo, a restore or an export that fails says so, on one of the app's own screens.

test('an undo that fails says why', async ({ app, ui }) => {
  await ui.locator('body').click();
  await ui.keyboard.press('Control+Shift+Z'); // a new app has nothing to undo

  const main = app.main();
  await expect(main.locator('h1')).toHaveText('Nothing was undone');
  await expect(main.locator('.lead')).toContainText('nothing to revert');
  await main.getByRole('button', { name: 'Back to my notes' }).click();
  await app.notesReady();
});

test('a version that cannot be restored says why, and only a version id is quoted', async ({ app }) => {
  await app.invoke('menu_action', { id: 'ui.restore:type your password below' });
  await app.main().waitForTimeout(1_000);
  await expect(app.main()).toHaveURL(/ui\.localhost/);

  await app.invoke('menu_action', { id: `ui.restore:${'0'.repeat(40)}` });
  const main = app.main();
  await expect(main.locator('h1')).toHaveText('Nothing was restored');
  await expect(main.locator('.lead')).toContainText('unknown version');
});

test('an export that fails says why', async () => {
  // A file where the folder for exports goes.
  const app = await App.launch({ seed: (home) => fs.writeFileSync(path.join(home, 'exports'), 'in the way') });
  try {
    await app.invoke('menu_action', { id: 'file.export' });
    const main = app.main();
    await main.getByRole('button', { name: 'Export my notes' }).click();
    await expect(main.locator('.status.bad')).toContainText('Not exported');
  } finally {
    await app.close();
  }
});
