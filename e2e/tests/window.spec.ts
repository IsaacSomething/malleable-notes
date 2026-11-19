import fs from 'node:fs';
import { test, expect } from '../support/fixtures';

// On Windows the menus are drawn by the page (titlebar.js, in a closed shadow root that selectors
// can't reach), so the menu tests use the keyboard, the way a keyboard user would.
const windows = process.platform === 'win32';

test.describe('Window, menus and UI history', () => {
  test('Help, About opens the About screen, and Back returns to the notes', async ({ app, ui }) => {
    test.skip(!windows, 'the in-window title bar is Windows only');
    await ui.keyboard.press('Alt+h'); // Help, with "Welcome Tour…" focused
    await ui.keyboard.press('ArrowDown'); // "App Size and Usage…"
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
    // UI menu, down to Theme, into it: "Light" is the first theme that can be picked.
    await ui.keyboard.press('Alt+u');
    for (let i = 0; i < 4; i++) await ui.keyboard.press('ArrowDown');
    await ui.keyboard.press('ArrowRight');
    await ui.keyboard.press('Enter');
    await expect(ui.locator('html')).toHaveAttribute('data-appearance', 'light', { timeout: 3_000 });
  });

  test('inside a submenu the arrow keys stay in it, and Left and Escape go back one level', async ({ ui }) => {
    test.skip(!windows, 'the in-window title bar is Windows only');
    const html = ui.locator('html');
    /** Open the UI menu and go down to its Theme row. */
    const toTheme = async () => {
      await ui.keyboard.press('Alt+u');
      for (let i = 0; i < 4; i++) await ui.keyboard.press('ArrowDown');
    };

    // Down moves to the next theme (it used to jump back to the top of the menu).
    await toTheme();
    await ui.keyboard.press('ArrowRight'); // Light
    await ui.keyboard.press('ArrowDown'); // Dark
    await ui.keyboard.press('Enter');
    await expect(html).toHaveAttribute('data-appearance', 'dark', { timeout: 3_000 });

    // Left goes back to the Theme row, and Right goes in again at the first theme that can be picked.
    await toTheme();
    await ui.keyboard.press('ArrowRight');
    await ui.keyboard.press('ArrowDown'); // Reading (Dark is the one in use, so it is skipped)
    await ui.keyboard.press('ArrowLeft');
    await ui.keyboard.press('ArrowRight'); // Light again
    await ui.keyboard.press('Enter');
    await expect(html).toHaveAttribute('data-appearance', 'light', { timeout: 3_000 });

    // Escape closes the submenu first and leaves the menu open: Right still goes in.
    await toTheme();
    await ui.keyboard.press('ArrowRight');
    await ui.keyboard.press('Escape');
    await ui.keyboard.press('ArrowRight'); // Dark (Light is the one in use)
    await ui.keyboard.press('Enter');
    await expect(html).toHaveAttribute('data-appearance', 'dark', { timeout: 3_000 });

    // Escape on the menu itself closes it, so Enter picks nothing.
    await toTheme();
    await ui.keyboard.press('Escape');
    await ui.keyboard.press('ArrowRight');
    await ui.keyboard.press('Enter');
    await new Promise((r) => setTimeout(r, 500));
    await expect(html).toHaveAttribute('data-appearance', 'dark');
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
