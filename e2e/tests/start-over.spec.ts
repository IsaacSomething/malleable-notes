import fs from 'node:fs';
import path from 'node:path';
import { test, expect, type Page } from '../support/fixtures';
import type { App } from '../support/app';

// File, Start Over can erase every note for good, so its screen is guarded like Reset to Default
// UI… (onboarding.js, guardedAction): a typed word, a click on the button, and a second click on it.
// The core checks the word too.

const titles = (ui: Page) =>
  ui.evaluate(async () => (await (window as any).notesApi.list({})).map((n: { title: string }) => n.title) as string[]);

/** A note to lose, then the Start Over screen. */
async function openStartOver(app: App, ui: Page) {
  await ui.evaluate(() => (window as any).notesApi.upsert({ kind: 'note', title: 'Keep me', body: 'precious' }));
  await app.menu('file.start_over');
  await expect(ui.locator('h1')).toHaveText('Start over');
  return {
    word: ui.locator('#confirm-word'),
    button: ui.locator('.actions .btn.erase'),
    eraseNotes: ui.getByRole('checkbox', { name: /Erase my notes/ }),
  };
}

test.describe('Start Over', () => {
  test('nothing is erased until the word is typed and the button clicked twice', async ({ app, ui }) => {
    const { word, button } = await openStartOver(app, ui);
    await expect(button).toHaveText('Erase and start over');
    await expect(button).toBeDisabled();

    await word.fill('yes please');
    await word.press('Enter');
    await expect(button).toBeDisabled();

    await word.fill('reset');
    await expect(button).toBeEnabled();
    await word.press('Enter'); // only moves to the button
    await expect(button).toBeFocused();

    // The first click only asks. The button stays where the pointer is, or the second click would miss.
    await button.scrollIntoViewIfNeeded();
    const before = (await button.boundingBox())!;
    await button.click();
    await expect(button).toHaveText('Click again to erase and start over');
    await expect(ui.locator('.status.warn')).toContainText('Nothing has changed yet');
    const after = (await button.boundingBox())!;
    expect(Math.abs(after.y - before.y)).toBeLessThan(3);
    expect(before.x + before.width / 2).toBeGreaterThan(after.x);
    expect(before.x + before.width / 2).toBeLessThan(after.x + after.width);

    // A double-click or a held key is not a second, deliberate click.
    await button.evaluate((b: HTMLButtonElement) => (b.click(), b.click()));
    await expect(button).toHaveText('Click again to erase and start over');

    // Leaving it too long takes the first click back.
    await expect(button).toHaveText('Erase and start over', { timeout: 8_000 });

    await button.click();
    await ui.waitForTimeout(900);
    await button.click();
    await expect(ui.locator('h1')).not.toHaveText('Start over', { timeout: 15_000 }); // the welcome screens
    await ui.getByRole('button', { name: 'Skip for now' }).click();
    await expect(ui).toHaveURL(/ui\.localhost/, { timeout: 15_000 });
    await app.notesReady();
    expect(await titles(ui)).not.toContain('Keep me');
  });

  test('changing a choice takes the first click back', async ({ app, ui }) => {
    const { word, button, eraseNotes } = await openStartOver(app, ui);
    await eraseNotes.uncheck();
    await word.fill('RESET');
    await button.click();
    await expect(button).toHaveText('Click again to start over');

    // Agreeing to start over is not agreeing to erase the notes.
    await eraseNotes.check();
    await expect(button).toHaveText('Erase and start over', { timeout: 2_000 });
    await expect(ui.locator('.status.warn')).toHaveCount(0);

    await button.click(); // a first click again
    await expect(button).toHaveText('Click again to erase and start over');
    await ui.getByRole('button', { name: 'Cancel' }).click();
    await expect(ui).toHaveURL(/ui\.localhost/, { timeout: 15_000 });
    expect(await titles(ui)).toContain('Keep me');
  });

  test('the notes can be exported first, and the copy outlives starting over', async ({ app, ui }) => {
    const { word, button } = await openStartOver(app, ui);
    await ui.getByRole('button', { name: 'Export my notes' }).click();
    const status = ui.locator('.export .status.ok');
    await expect(status).toContainText('Exported 1 item to ');
    await expect(ui.getByRole('button', { name: 'Open the folder' })).toBeVisible(); // not clicked: it starts Explorer
    const folder = (await status.locator('span').first().innerText()).replace('Exported 1 item to ', '');
    const [name] = fs.readdirSync(path.join(folder, 'markdown'));
    const copy = path.join(folder, 'markdown', name);
    expect(fs.readFileSync(copy, 'utf8')).toContain('precious');
    await expect(ui.locator('h1')).toHaveText('Start over'); // exporting starts nothing over

    await word.fill('reset');
    await button.click();
    await ui.waitForTimeout(900);
    await button.click();
    await expect(ui.getByRole('button', { name: 'Skip for now' })).toBeVisible({ timeout: 15_000 });
    expect(fs.readFileSync(copy, 'utf8')).toContain('precious');
  });

  test('the core refuses without the word', async ({ app, ui }) => {
    await openStartOver(app, ui);
    const key = new URL(ui.url()).searchParams.get('key'); // as the screen itself sends it
    for (const confirm of ['', 'yes']) {
      const args = { confirm, erase_notes: true, reset_ui: true, forget_ai: true };
      await expect(app.invoke('setup_call', { op: 'start_over', args, key })).rejects.toThrow(/Type RESET to confirm/);
    }
    await ui.getByRole('button', { name: 'Cancel' }).click();
    await expect(ui).toHaveURL(/ui\.localhost/, { timeout: 15_000 });
    expect(await titles(ui)).toContain('Keep me');
  });
});
