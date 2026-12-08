// Web links: a click in a note puts up the app's own card, and nothing is opened without it.
// "Open link" is never clicked here: it would start the real web browser.
import { test, expect } from '../support/fixtures';
import type { App } from '../support/app';
import type { Page } from '@playwright/test';

const cards = (app: App) => app.context.pages().filter((p) => p.url().includes('/link.html'));

async function card(app: App): Promise<Page> {
  await expect.poll(() => cards(app).length, { message: 'the link card to appear' }).toBe(1);
  const page = cards(app)[0];
  await page.waitForLoadState('domcontentloaded');
  return page;
}

async function noteWith(ui: Page, body: string) {
  await ui.getByRole('button', { name: 'New note', exact: true }).click();
  await ui.locator('.body-input > div').fill(body);
  await ui.locator('.toolbar-actions').getByRole('button', { name: 'Preview' }).click();
}

test.describe('Links', () => {
  test('a Markdown link asks before opening, and Cancel keeps you in your note', async ({ app, ui }) => {
    await noteWith(ui, 'See [the docs](https://example.com/a_(b)?q=1) and https://example.org/x.');
    const link = ui.locator('.body-preview a', { hasText: 'the docs' });
    await expect(link).toHaveAttribute('href', 'https://example.com/a_(b)?q=1');
    await expect(ui.locator('.body-preview a').nth(1)).toHaveAttribute('href', 'https://example.org/x');

    await link.click();
    let ask = await card(app);
    await expect(ask.locator('#site')).toHaveText('example.com');
    await expect(ask.locator('#address')).toHaveText('https://example.com/a_(b)?q=1');
    await expect(ask.getByRole('button', { name: 'Cancel' })).toBeFocused();
    await ask.getByRole('button', { name: 'Cancel' }).click();
    await expect.poll(() => cards(app).length).toBe(0);
    await expect(ui).toHaveURL(/ui\.localhost/);
    await expect(ui.locator('.body-preview')).toBeVisible();

    // A second question works too: the card is made anew each time.
    await ui.waitForTimeout(800); // links.rs ignores a second ask this soon
    await ui.locator('.body-preview a').nth(1).click();
    ask = await card(app);
    await expect(ask.locator('#site')).toHaveText('example.org');
    await ask.keyboard.press('Escape');
    await expect.poll(() => cards(app).length).toBe(0);
  });

  test('the notes page cannot answer its own question or open anything else', async ({ app, ui }) => {
    const refused = (cmd: string, args: object) =>
      ui.evaluate(
        ([cmd, args]) => (window as any).__TAURI_INTERNALS__.invoke(cmd, args).then(() => 'answered', () => 'refused'),
        [cmd, args] as const,
      );
    await expect(refused('link_answer', { open: 'https://example.com/' })).resolves.toBe('refused');
    await expect(refused('link_pending', {})).resolves.toBe('refused');
    await expect(refused('link_open', { url: 'file:///C:/Windows/win.ini' })).resolves.toBe('refused');
    await expect(refused('link_open', { url: 'javascript:alert(1)' })).resolves.toBe('refused');
    expect(cards(app)).toHaveLength(0);
  });
});
