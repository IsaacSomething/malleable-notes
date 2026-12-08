import fs from 'node:fs';
import { test, expect, type Page } from '../support/fixtures';
import type { App } from '../support/app';

// UI, Reset to Default UI… replaces the interface with the original one, so it is not something to
// do by accident: the menu item only opens a confirmation screen (onboarding.js, resetUiView), which
// wants a word typed, a click on the button, and a second click on it. The core checks the word too.

const CUSTOM_TITLE = 'My own interface';

/** Give the UI a look of its own, so a reset has something to take away. */
async function customiseUi(app: App, ui: Page): Promise<void> {
  const file = app.uiFile('index.html');
  fs.writeFileSync(file, fs.readFileSync(file, 'utf8').replace('<title>Notes</title>', `<title>${CUSTOM_TITLE}</title>`));
  await expect(ui).toHaveTitle(CUSTOM_TITLE, { timeout: 15_000 }); // the file watcher reloads the page
}

const uiTitle = (app: App) => /<title>(.*?)<\/title>/.exec(fs.readFileSync(app.uiFile('index.html'), 'utf8'))?.[1];

test.describe('Reset to Default UI', () => {
  test('the menu item only asks; nothing changes until the word is typed and the button clicked twice', async ({ app, ui }) => {
    await customiseUi(app, ui);

    await app.menu('ui.reset');
    await expect(ui).toHaveURL(/onboarding\.html/);
    await expect(ui.locator('h1')).toHaveText('Reset to the default interface');
    expect(uiTitle(app)).toBe(CUSTOM_TITLE);

    const word = ui.locator('#confirm-word');
    const button = ui.locator('.actions .btn.erase');
    await expect(word).toBeFocused();
    await expect(button).toBeDisabled();
    await expect(button).toHaveText('Reset the interface');

    // Not the word: the button stays off. Enter in the box never resets.
    await word.fill('res');
    await expect(button).toBeDisabled();
    await word.fill('yes please');
    await word.press('Enter');
    await expect(button).toBeDisabled();
    expect(uiTitle(app)).toBe(CUSTOM_TITLE);

    // The word (any case) turns the button on. Enter only moves to it.
    await word.fill('reset');
    await expect(button).toBeEnabled();
    await word.press('Enter');
    await expect(button).toBeFocused();
    expect(uiTitle(app)).toBe(CUSTOM_TITLE);

    // A first click does not reset: the button asks to be clicked again. It stays where the pointer
    // is (its label is longer, so it grows to the left, but not up or down), or the second click
    // would land beside it.
    const before = (await button.boundingBox())!;
    await button.click();
    await expect(button).toHaveText('Click again to reset the interface');
    await expect(ui.locator('.status.warn')).toBeVisible();
    const after = (await button.boundingBox())!;
    expect(Math.abs(after.y - before.y)).toBeLessThan(3);
    const pointerX = before.x + before.width / 2;
    expect(pointerX).toBeGreaterThan(after.x);
    expect(pointerX).toBeLessThan(after.x + after.width);
    await expect(button).toHaveClass(/armed/);
    await expect(ui.locator('.status.warn')).toContainText('Nothing has changed yet');
    expect(uiTitle(app)).toBe(CUSTOM_TITLE);

    // A second click in the same moment (a double-click, a held key) is not a deliberate one.
    await button.evaluate((b: HTMLButtonElement) => (b.click(), b.click()));
    await expect(button).toHaveText('Click again to reset the interface');
    expect(uiTitle(app)).toBe(CUSTOM_TITLE);

    // A moment later the second click is the one that does it, and the notes come back.
    await ui.waitForTimeout(900);
    await button.click();
    await expect(ui).toHaveURL(/ui\.localhost/, { timeout: 15_000 });
    await expect(ui).toHaveTitle('Notes', { timeout: 15_000 });
    expect(uiTitle(app)).toBe('Notes');
    await app.notesReady();
  });

  test('changing the word takes the first click back, and so does waiting', async ({ app, ui }) => {
    await customiseUi(app, ui);
    await app.menu('ui.reset');
    const word = ui.locator('#confirm-word');
    const button = ui.locator('.actions .btn.erase');

    await word.fill('RESET');
    await button.click();
    await expect(button).toHaveText('Click again to reset the interface');
    // Typing again starts over. (`press` puts the caret at the start of a box it refocuses, so go to the end.)
    await word.press('End');
    await word.press('Backspace');
    await expect(button).toHaveText('Reset the interface', { timeout: 2_000 }); // at once, not after the 5 seconds
    await expect(button).toBeDisabled();
    await word.press('t');
    await expect(button).toBeEnabled();
    await expect(button).toHaveText('Reset the interface');

    // The second click has to come soon after the first.
    await button.click();
    await expect(button).toHaveText('Click again to reset the interface');
    await expect(button).toHaveText('Reset the interface', { timeout: 8_000 });
    await expect(ui.locator('.status.warn')).toHaveCount(0); // the "click again" note went with it
    expect(uiTitle(app)).toBe(CUSTOM_TITLE);
  });

  test('Cancel leaves the interface as it is', async ({ app, ui }) => {
    await customiseUi(app, ui);
    await app.menu('ui.reset');
    await ui.locator('#confirm-word').fill('reset');
    await ui.locator('.actions .btn.erase').click(); // armed, but not confirmed
    await ui.getByRole('button', { name: 'Cancel' }).click();
    await expect(ui).toHaveURL(/ui\.localhost/, { timeout: 15_000 });
    await expect(ui).toHaveTitle(CUSTOM_TITLE);
    expect(uiTitle(app)).toBe(CUSTOM_TITLE);
  });

  test("the recovery page's button asks the same way, and resets nothing by itself", async ({ app, ui }) => {
    // An empty index.html is what makes the app show its recovery page.
    fs.writeFileSync(app.uiFile('index.html'), '');
    await expect(ui.locator('h1')).toHaveText("The UI can't be shown", { timeout: 15_000 });

    await ui.getByRole('button', { name: 'Reset to default UI…' }).click();
    await expect(ui).toHaveURL(/onboarding\.html/);
    await expect(ui.locator('h1')).toHaveText('Reset to the default interface');
    expect(fs.readFileSync(app.uiFile('index.html'), 'utf8')).toBe(''); // asking changed nothing

    await ui.locator('#confirm-word').fill('reset');
    const button = ui.locator('.actions .btn.erase');
    await button.click();
    await ui.waitForTimeout(900);
    await button.click();
    await expect(ui).toHaveTitle('Notes', { timeout: 15_000 });
    expect(uiTitle(app)).toBe('Notes');
  });

  test('the reset is one undo step: the interface from before it comes back', async ({ app, ui }) => {
    await customiseUi(app, ui);
    await app.menu('ui.reset');
    await ui.locator('#confirm-word').fill('RESET');
    const button = ui.locator('.actions .btn.erase');
    await button.click();
    await ui.waitForTimeout(900);
    await button.click();
    await expect(ui).toHaveTitle('Notes', { timeout: 15_000 });

    // It is the newest version, and undoing it brings the customised interface back.
    const versions = (await app.invoke('ui_history', {})) as Array<{ summary: string }>;
    expect(versions[0].summary).toContain('[reset]');
    await app.invoke('ui_revert', {});
    await expect(ui).toHaveTitle(CUSTOM_TITLE, { timeout: 15_000 });
    expect(uiTitle(app)).toBe(CUSTOM_TITLE);
  });
});
