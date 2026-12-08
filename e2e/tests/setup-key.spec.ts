import fs from 'node:fs';
import path from 'node:path';
import { test, expect } from '../support/fixtures';

// The setup screens share the main web view with the AI-written notes page, and `setup_call` is
// theirs alone. Who may call it can't be judged by what the web view is showing when the core gets
// round to a request: the notes page can open a screen and still have requests on their way.

test.describe('Setup operations', () => {
  test('a screen on its way does not let the notes page run them', async ({ app, ui }) => {
    await ui.evaluate(() => {
      const invoke = (window as any).__TAURI_INTERNALS__.invoke;
      // Ask for a screen of the app's own, and keep asking for a setup operation until the page is gone.
      invoke('menu_action', { id: 'file.trash' });
      const fire = () => {
        for (let i = 0; i < 20; i++) invoke('setup_call', { op: 'set_notes_access', args: { mode: 'allow' } }).catch(() => {});
        setTimeout(fire);
      };
      fire();
    });
    await expect(ui.locator('h1')).toHaveText('Trash');
    await ui.waitForTimeout(1_000); // whatever was still queued has been answered
    expect(fs.readFileSync(path.join(app.home, 'config.toml'), 'utf8')).not.toContain('notes_access = "allow"');
  });

  test('the key in the screen’s address stays out of the notes page’s reach', async ({ app, ui }) => {
    await app.menu('file.trash');
    await expect(ui.locator('h1')).toHaveText('Trash');
    const key = new URL(ui.url()).searchParams.get('key')!;
    expect(key).toMatch(/^[0-9a-f]{32}$/);

    // Back to the notes: nothing the page can ask about where it has been holds the address.
    await app.invoke('setup_call', { op: 'close', args: {}, key }).catch(() => {}); // the screen goes away under the call
    await app.notesReady();
    const known = await ui.evaluate(() => {
      const w = window as any;
      return JSON.stringify([
        location.href,
        document.referrer,
        w.navigation.entries().map((e: { url: string }) => e.url),
        performance.getEntries().map((e) => e.name),
        w.__TAURI_INTERNALS__.metadata,
      ]);
    });
    expect(known).toContain('ui.localhost');
    expect(known).not.toContain(key);
  });
});
