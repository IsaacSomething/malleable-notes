import { test, expect } from '../support/fixtures';

test.describe('First run', () => {
  test.use({ firstRun: true });

  test('the welcome screens name the app and end in the notes, with a welcome note', async ({ app, ui }) => {
    await expect(ui.locator('h1')).toHaveText('Notes that become whatever you need');
    await ui.getByRole('button', { name: 'Continue' }).click();

    await expect(ui.locator('h1')).toHaveText('Name your app');
    await ui.getByLabel('Name').fill('Field Notes');
    await ui.getByRole('button', { name: 'Continue' }).click();

    await expect(ui.locator('h1')).toHaveText('Choose how it looks');
    await ui.getByRole('button', { name: 'Continue' }).click();

    await expect(ui.locator('h1')).toHaveText('Connect your AI');
    await ui.getByRole('button', { name: 'Skip for now' }).click();

    await app.notesReady();
    await expect(ui.locator('.note-row')).toHaveCount(1); // the welcome note
    const status = await app.invoke<{ app_name: string }>('app_status');
    expect(status.app_name).toBe('Field Notes');
  });

  test('Skip for now on the first screen goes straight to the notes', async ({ app, ui }) => {
    await ui.getByRole('button', { name: 'Skip for now' }).click();
    await app.notesReady();
    await expect(ui.locator('.statusbar')).toBeVisible();
  });
});
