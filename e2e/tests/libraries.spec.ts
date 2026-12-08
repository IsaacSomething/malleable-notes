import fs from 'node:fs';
import { App } from '../support/app';
import { MockRegistry } from '../support/mock-registry';
import { test, expect } from '@playwright/test';

// UI, Libraries: looking a package up, adding it, being told it is out of date, updating and
// removing it (libraries.rs; the screen is librariesView in shell/onboarding.js).

test('a library can be added, found to be out of date, updated, used and removed', async () => {
  const registry = new MockRegistry();
  await registry.start();
  const app = await App.launch({ env: { MALLEABLE_NOTES_REGISTRY: registry.url } });
  try {
    const page = app.main();
    const file = () => fs.readFileSync(app.uiFile('vendor/mini/core.js'), 'utf8');
    const use = () => app.main().evaluate(() => import('/vendor/mini/mini.js' as string).then((m) => m.answer));

    await app.menu('ui.libraries');
    await expect(page.locator('h1')).toHaveText('Libraries');
    await expect(page.getByText('None added yet.')).toBeVisible();
    // Nothing is asked of the registry until the user asks.
    expect(registry.requests).toEqual([]);

    await page.getByLabel('Package name').fill('mini');
    await page.getByRole('button', { name: 'Look up' }).click();
    const card = page.locator('.panel.found');
    await expect(card).toContainText('mini 1.0.0');
    await expect(card).toContainText('Published by someone');
    await expect(card).toContainText('12 downloads last week');
    await expect(card).toContainText('Few people use this');
    await expect(card).toContainText('Something wrong in mini');
    // Looking is not adding.
    expect(fs.existsSync(app.uiFile('vendor/mini'))).toBe(false);

    await card.getByRole('button', { name: 'Add mini 1.0.0' }).click();
    await expect(page.getByText('Added mini 1.0.0')).toBeVisible();
    expect(file()).toContain('from 1.0.0');
    expect(fs.readFileSync(app.uiFile('vendor/LIBRARIES.md'), 'utf8')).toContain("import('/vendor/mini/mini.js')");

    registry.latest = '1.1.0';
    await page.getByRole('button', { name: 'Check for updates' }).click();
    const row = page.locator('.panel.library');
    await expect(row).toContainText('1.1.0 is out');
    await expect(row).toContainText('Something wrong in mini');
    expect(file()).toContain('from 1.0.0'); // checking changes nothing

    await row.getByRole('button', { name: 'Update…' }).click();
    await card.getByRole('button', { name: 'Change to 1.1.0' }).click();
    await expect(row).toContainText('mini 1.1.0');
    expect(file()).toContain('from 1.1.0');

    // The notes page can load it. (The test is back so quickly that the file watcher's reload for the
    // update can still be on its way, so this is tried again if the page goes from under it.)
    await page.getByRole('button', { name: 'Back to my notes' }).click();
    await app.notesReady();
    await expect(async () => expect(await use()).toBe('from 1.1.0')).toPass({ timeout: 15_000 });

    // A change to its files shows.
    fs.writeFileSync(app.uiFile('vendor/mini/core.js'), "export const answer = 'someone else';\n");
    // That late reload can also take the request with it, before the app has it: ask until the screen is there.
    await expect(async () => {
      await app.menu('ui.libraries');
      await expect(page.locator('h1')).toHaveText('Libraries', { timeout: 2_000 });
    }).toPass({ timeout: 15_000 });
    await expect(row).toContainText('Its files have changed since you added it');
    // Adding the same version again puts it right.
    await page.getByLabel('Package name').fill('mini');
    await page.getByRole('button', { name: 'Look up' }).click();
    await card.getByRole('button', { name: 'Add mini 1.1.0' }).click();
    await expect(row).not.toContainText('Its files have changed');
    expect(file()).toContain('from 1.1.0');

    await row.getByRole('button', { name: 'Remove' }).click();
    await expect(page.getByText('None added yet.')).toBeVisible();
    expect(fs.existsSync(app.uiFile('vendor/mini'))).toBe(false);
    expect(fs.existsSync(app.uiFile('vendor/alpine.min.js'))).toBe(true);
  } finally {
    await app.close();
    await registry.stop();
  }
});
