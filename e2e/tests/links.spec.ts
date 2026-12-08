// Web links: a click on one puts up the app's own card, and nothing is opened without it.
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

/** The starting interface draws no links; these stand for ones an AI added. */
const draw = (ui: Page, links: [words: string, address: string][]) =>
  ui.evaluate((links) => {
    const box = document.createElement('div');
    box.id = 'links';
    box.style.cssText = 'position:fixed; right:24px; bottom:60px; z-index:1000; display:flex; gap:16px';
    for (const [words, address] of links) {
      const a = document.createElement('a');
      a.href = address;
      a.textContent = words;
      box.append(a);
    }
    document.body.append(box);
  }, links);

test.describe('Links', () => {
  test('a web link asks before opening, and Cancel keeps you where you were', async ({ app, ui }) => {
    await draw(ui, [['the docs', 'https://example.com/a_(b)?q=1'], ['elsewhere', 'https://example.org/x']]);
    await ui.locator('#links a', { hasText: 'the docs' }).click();
    let ask = await card(app);
    await expect(ask.locator('#site')).toHaveText('example.com');
    await expect(ask.locator('#address')).toHaveText('https://example.com/a_(b)?q=1');
    await expect(ask.getByRole('button', { name: 'Cancel' })).toBeFocused();
    await ask.getByRole('button', { name: 'Cancel' }).click();
    await expect.poll(() => cards(app).length).toBe(0);
    await expect(ui).toHaveURL(/ui\.localhost/);
    await expect(ui.locator('#links')).toBeVisible();

    // A second question works too: the card is made anew each time.
    await ui.waitForTimeout(800); // links.rs ignores a second ask this soon
    await ui.locator('#links a', { hasText: 'elsewhere' }).click();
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
