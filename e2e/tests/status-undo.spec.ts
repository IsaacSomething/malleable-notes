import { test, expect } from '../support/fixtures';

// The status bar's Undo link goes back to the version before the AI's last change. That cannot itself be
// undone from the bar, so the link asks first (a confirm dialog naming the change).

test.describe('Undo in the status bar, after an AI change', () => {
  test.use({ aiModel: 'mock-vision' });

  test('asks before it undoes, and only an OK from the dialog does', async ({ app, ui, mock }) => {
    mock.reply = (req) =>
      req.messages.some((m) => m.role === 'tool')
        ? { text: 'I renamed the window.' }
        : {
            toolCall: {
              name: 'ui_patch_file',
              arguments: {
                path: 'index.html',
                search: '<title>Notes</title>',
                replace: '<title>Notes, by the AI</title>',
                summary: 'Rename the window',
              },
            },
          };
    const panel = await app.openPanel();
    await panel.locator('#input').fill('Rename the window');
    await panel.locator('#input').press('Enter');
    await expect(panel.locator('#status')).toContainText('ready', { timeout: 30_000 });
    await expect(panel.locator('.msg.agent').last()).toContainText('I renamed the window.');
    await app.notesReady();
    await expect(ui).toHaveTitle('Notes, by the AI');

    const undo = ui.locator('.sb-change .sb-link');
    const dialog = ui.locator('dialog.sb-confirm');
    await expect(undo).toBeVisible();
    await expect(dialog).toBeHidden();

    // Clicking Undo only asks. The dialog names the change, and nothing has been undone.
    await undo.click();
    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText('Undo this change?');
    await expect(dialog.locator('.sb-confirm-what')).toHaveText('Rename the window');
    await expect(ui).toHaveTitle('Notes, by the AI');

    // Cancel is what has the focus, so Enter by accident cancels; the button does too.
    await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeFocused();
    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(dialog).toBeHidden();
    await expect(ui).toHaveTitle('Notes, by the AI');

    // Escape cancels.
    await undo.click();
    await expect(dialog).toBeVisible();
    await ui.keyboard.press('Escape');
    await expect(dialog).toBeHidden();
    await expect(ui).toHaveTitle('Notes, by the AI');

    // So does a click on the dimmed page, but not one inside the dialog's own text.
    await undo.click();
    await expect(dialog).toBeVisible();
    await dialog.locator('.sb-confirm-note').click();
    await expect(dialog).toBeVisible();
    await ui.mouse.click(8, 60);
    await expect(dialog).toBeHidden();
    await expect(ui).toHaveTitle('Notes, by the AI');

    // The dialog's own Undo does it.
    await undo.click();
    await dialog.getByRole('button', { name: 'Undo' }).click();
    await expect(ui).toHaveTitle('Notes', { timeout: 15_000 });
    await app.notesReady();
    await expect(ui.locator('.sb-change')).toHaveCount(0); // nothing left to undo
  });
});
