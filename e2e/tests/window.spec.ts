import fs from 'node:fs';
import { test, expect } from '../support/fixtures';

// On Windows the menus are drawn by the page (titlebar.js, in a closed shadow root that selectors
// can't reach), so the menu tests use the keyboard, the way a keyboard user would.
const windows = process.platform === 'win32';

test.describe('Window, menus and UI history', () => {
  test('Help, About opens the About screen, and Back returns to the notes', async ({ app, ui }) => {
    test.skip(!windows, 'the in-window title bar is Windows only');
    await ui.keyboard.press('Alt+h'); // Help, with "Welcome Tour…" focused
    await ui.keyboard.press('ArrowDown'); // "About Malleable Notes"
    await ui.keyboard.press('Enter');
    await expect(ui).toHaveURL(/onboarding\.html/);
    await expect(ui.locator('h1')).toHaveText('Malleable Notes');
    await expect(ui.locator('.facts')).toContainText('Version');
    await ui.getByRole('button', { name: 'Back to my notes' }).click();
    await app.notesReady();
  });

  test('UI, Theme switches between light, dark, reading and the system look', async ({ app, ui }) => {
    for (const look of ['light', 'dark', 'reading']) {
      await app.menu(`ui.theme:${look}`);
      await expect(ui.locator('html')).toHaveAttribute('data-appearance', look);
    }
    // It is remembered in the settings.
    await expect.poll(() => fs.readFileSync(`${app.home}/config.toml`, 'utf8')).toContain('appearance = "reading"');
    await app.menu('ui.theme:system');
    await expect(ui.locator('html')).not.toHaveAttribute('data-appearance', /.+/);
  });

  test('a theme can be picked from the UI menu with the keyboard', async ({ ui }) => {
    test.skip(!windows, 'the in-window title bar is Windows only');
    test.fail(
      true,
      'Known bug (titlebar.js): the rows of the Theme and Restore Version submenus have no tabIndex, so focus never ' +
        'enters them, and ArrowDown inside a submenu jumps back to the top-level items. Remove this line once fixed.',
    );
    // UI menu, down to Theme, into it: "Light" is the first theme that can be picked.
    await ui.keyboard.press('Alt+u');
    for (let i = 0; i < 4; i++) await ui.keyboard.press('ArrowDown');
    await ui.keyboard.press('ArrowRight');
    await ui.keyboard.press('Enter');
    await expect(ui.locator('html')).toHaveAttribute('data-appearance', 'light', { timeout: 3_000 });
  });

  test('a UI file changed on disk reloads the app, and Ctrl+Shift+Z undoes it', async ({ app, ui }) => {
    const index = app.uiFile('index.html');
    const original = fs.readFileSync(index, 'utf8');
    fs.writeFileSync(index, original.replace('<title>Notes</title>', '<title>Notes, edited by hand</title>'));
    await expect(ui).toHaveTitle('Notes, edited by hand');
    await app.newestVersion('[manual]'); // saved as a version (a moment after the reload)
    await app.notesReady();

    await ui.evaluate(() => (document.activeElement as HTMLElement | null)?.blur()); // not inside a text field
    await ui.keyboard.press('Control+Shift+Z');
    await expect(ui).toHaveTitle('Notes');
    await expect.poll(() => fs.readFileSync(index, 'utf8')).toBe(original);
  });

  test('View All Changes lists every version, and an old one can be restored', async ({ app, ui }) => {
    const index = app.uiFile('index.html');
    const original = fs.readFileSync(index, 'utf8');
    fs.writeFileSync(index, original.replace('<title>Notes</title>', '<title>Version two</title>'));
    await expect(ui).toHaveTitle('Version two');
    await app.newestVersion('[manual]');

    await app.menu('ui.history_all');
    await expect(ui).toHaveURL(/onboarding\.html/);
    await expect(ui.locator('h1')).toHaveText('All changes');
    const rows = ui.locator('.panel');
    await expect(rows.first()).toContainText('current');
    await expect(rows.first()).toContainText('Edited by hand');
    expect(await rows.count()).toBeGreaterThanOrEqual(2);

    await rows.nth(1).getByRole('button', { name: 'Restore' }).click();
    await expect(ui.locator('.status.ok')).toContainText('Restored version');
    await ui.getByRole('button', { name: 'Back to my notes' }).click();
    await app.notesReady();
    await expect(ui).toHaveTitle('Notes');
  });
});
