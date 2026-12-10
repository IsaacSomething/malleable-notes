import fs from 'node:fs';
import { test, expect } from '../support/fixtures';

// On Windows the menus are drawn by the page (titlebar.js, in a closed shadow root that selectors
// can't reach), so the menu tests use the keyboard, the way a keyboard user would.
const windows = process.platform === 'win32';

test.describe('Window, menus and UI history', () => {
  test('Help, About opens a dialog over the notes, reached with the keyboard', async ({ app, ui }) => {
    test.skip(!windows, 'the in-window title bar is Windows only');
    await ui.keyboard.press('Alt+h'); // Help, with "Welcome Tour" focused
    await ui.keyboard.press('ArrowDown'); // "Keyboard Shortcuts"
    await ui.keyboard.press('ArrowDown'); // "App Size and Usage"
    await ui.keyboard.press('ArrowDown'); // "Ideas to Build"
    await ui.keyboard.press('ArrowDown'); // "About Malleable Notes"
    await ui.keyboard.press('Enter');
    const dialog = ui.locator('mn-dialog[data-name="about"]');
    await expect(dialog).toBeVisible();
    await expect(dialog).toHaveAttribute('aria-label', 'Malleable Notes');
    await expect(ui).not.toHaveURL(/onboarding\.html/);
    await app.menu('help.shortcuts'); // one dialog at a time
    await expect(ui.locator('mn-dialog')).toHaveCount(1);
    await expect(dialog).toHaveCount(0);
    await ui.keyboard.press('Escape');
    await expect(ui.locator('mn-dialog')).toHaveCount(0);
    await app.notesReady();
  });

  // A dialog lives in a closed shadow root, so its text can't be read from here (what it shows is
  // unit-tested in dialogs.rs). What can be seen is that it is on the page, and that it goes away.
  test('Help, Keyboard Shortcuts opens a dialog over the notes, and Esc closes it', async ({ app, ui }) => {
    const dialog = ui.locator('mn-dialog[data-name="shortcuts"]');
    await expect(dialog).toHaveCount(0);
    await app.menu('help.shortcuts');
    await expect(dialog).toBeVisible();
    await expect(ui).not.toHaveURL(/onboarding\.html/); // a dialog, not a screen: the notes stay where they are
    await app.menu('help.shortcuts'); // chosen again while it shows: still just the one
    await expect(dialog).toHaveCount(1);
    await ui.keyboard.press('Escape');
    await expect(dialog).toHaveCount(0);
    await app.notesReady();
  });

  test('the dialog is reached from the Help menu with the keyboard', async ({ ui }) => {
    test.skip(!windows, 'the in-window title bar is Windows only');
    await ui.keyboard.press('Alt+h'); // Help, with "Welcome Tour" focused
    await ui.keyboard.press('ArrowDown'); // "Keyboard Shortcuts"
    await ui.keyboard.press('Enter');
    await expect(ui.locator('mn-dialog[data-name="shortcuts"]')).toBeVisible();
    await ui.keyboard.press('Escape');
    await expect(ui.locator('mn-dialog')).toHaveCount(0);
  });

  // The screen looks at the real computer (is Ollama there, which models), so only what shows either
  // way is checked.
  test('AI, Local Models shows the four Ollama steps and the voice part, and Back returns to the notes', async ({ app, ui }) => {
    await app.menu('ai.local_models');
    await expect(ui).toHaveURL(/onboarding\.html/);
    await expect(ui.locator('h1')).toHaveText('Local models');
    await expect(ui.locator('h2')).toHaveText(['Language model: Ollama', 'Voice: speech to text', 'Voice: reading aloud (text to speech)']);
    const parts = ui.locator('#ollama-steps .panel.found');
    await expect(parts).toHaveCount(4, { timeout: 15_000 });
    for (const [i, title] of ['1. Install Ollama', '2. Start Ollama', '3. Download a model', '4. Use it in'].entries()) {
      await expect(parts.nth(i)).toContainText(title);
    }
    await expect(parts.nth(2)).toContainText('ollama pull ');
    await ui.getByRole('button', { name: 'Back to my notes' }).click();
    await app.notesReady();
  });

  // Set Up AI is a screen of its own, not step 4 of the welcome flow: no step count, no Skip, and
  // the only way out is back to the notes. (The flow's own step is checked in first-run.spec.ts.)
  test('Local Models is in the AI menu, after Set Up AI', async ({ ui }) => {
    test.skip(!windows, 'the in-window title bar is Windows only');
    await ui.keyboard.press('Alt+a'); // AI, with "AI Panel" focused
    await ui.keyboard.press('ArrowDown'); // "Set Up AI"
    await ui.keyboard.press('ArrowDown'); // "Local Models"
    await ui.keyboard.press('Enter');
    await expect(ui).toHaveURL(/onboarding\.html/);
    await expect(ui.locator('h1')).toHaveText('Local models');
  });

  test('AI, Set Up AI is its own screen, apart from the welcome flow, and Back returns to the notes', async ({ app, ui }) => {
    await app.menu('ai.setup');
    await expect(ui).toHaveURL(/onboarding\.html/);
    await expect(ui.locator('h1')).toHaveText('Set up AI');
    await expect(ui.getByRole('heading', { name: 'Found on this computer' })).toBeVisible();
    await expect(ui.locator('#step-label')).toHaveText('');
    await expect(ui.locator('.progress')).toBeHidden();
    await expect(ui.getByRole('button', { name: 'Skip for now' })).toHaveCount(0);
    await expect(ui.getByRole('button', { name: 'Continue' })).toHaveCount(0);
    await ui.getByRole('button', { name: 'Back to my notes' }).click();
    await app.notesReady();
  });

  test('Help, Ideas to Build lists the ideas, and Back returns to the notes', async ({ app, ui }) => {
    await app.menu('help.ideas');
    await expect(ui).toHaveURL(/onboarding\.html/);
    await expect(ui.locator('h1')).toHaveText('Ideas to build');
    const ideas = ui.locator('.facts > div');
    await expect(ideas).toHaveCount(22);
    for (const title of ['Markdown, with or without a preview', 'A tier list', 'Whiteboard scratch pad', 'An archive', 'A Kanban board', 'Charts of your notes']) {
      await expect(ui.locator('.facts'), title).toContainText(title);
    }
    // Every idea comes with a prompt, and the two words that use it.
    await expect(ui.locator('.idea-prompt .prompt-text')).toHaveCount(22);
    await expect(ui.getByRole('button', { name: /^Copy prompt/ })).toHaveCount(22);
    await expect(ui.getByRole('button', { name: /^Use in AI panel/ })).toHaveCount(22);
    await ui.getByRole('button', { name: 'Back to my notes' }).click();
    await app.notesReady();
  });

  test('Help, Ideas to Build: Copy prompt copies it, and Use in AI panel puts it in the panel without sending it', async ({ app, ui }) => {
    await app.menu('help.ideas');
    await expect(ui.locator('h1')).toHaveText('Ideas to build');
    const tiers = ui.locator('.facts > div', { has: ui.getByRole('heading', { name: 'A tier list', exact: true }) });
    const prompt = (await tiers.locator('.prompt-text').textContent()) ?? '';
    expect(prompt).toContain('tier list');

    await tiers.getByRole('button', { name: /^Copy prompt/ }).click();
    await expect(ui.locator('.toast')).toHaveText('Copied');

    await tiers.getByRole('button', { name: /^Use in AI panel/ }).click();
    const panel = await app.panel();
    await expect(panel.locator('#input')).toHaveValue(prompt);
    await expect(panel.locator('.msg.user')).toHaveCount(0); // put in the box, not sent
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
