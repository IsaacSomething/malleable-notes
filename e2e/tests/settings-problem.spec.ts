import { test as base, expect } from '@playwright/test';
import fs from 'node:fs';
import path from 'node:path';
import { App } from '../support/app';

// A settings file with a mistake in it. The app used to end without a word; now it starts, says what
// happened on screen, and keeps the file.

/** The copies of config.toml the app set aside. */
const kept = (app: App) => fs.readdirSync(app.home).filter((f) => f.startsWith('config-broken-'));

base('a broken config.toml is kept, said so on screen, and the notes still open', async () => {
  // `http_enabled = false` is carried over, which also keeps this copy off the default port.
  const broken = '[mcp]\nhttp_enabled = false\n[hotkeys\n';
  const app = await App.launch({ config: broken });
  try {
    const main = app.main();
    await expect(main.locator('h1')).toHaveText('There is a problem with your settings');
    await expect(main.locator('.lead')).toContainText('config.toml has a mistake in it (line 3)');
    expect(kept(app)).toHaveLength(1);
    await expect(main.locator('.lead')).toContainText(kept(app)[0]);
    expect(fs.readFileSync(path.join(app.home, kept(app)[0]), 'utf8')).toBe(broken);

    await main.getByRole('button', { name: 'Back to my notes' }).click();
    await app.notesReady();
  } finally {
    await app.close();
  }
});

base('a mistake made while the app runs is not written over by a menu choice', async () => {
  const app = await App.launch();
  try {
    const file = path.join(app.home, 'config.toml');
    const broken = `${fs.readFileSync(file, 'utf8')}\n[hotkeys\n`;
    fs.writeFileSync(file, broken);

    await app.menu('ui.theme:dark');
    const main = app.main();
    await expect(main.locator('h1')).toHaveText('There is a problem with your settings');
    await expect(main.locator('.lead')).toContainText('nothing was saved');
    expect(fs.readFileSync(file, 'utf8')).toBe(broken);

    await main.getByRole('button', { name: 'Back to my notes' }).click();
    await app.notesReady();
    await expect(app.main().locator('html')).not.toHaveAttribute('data-appearance', 'dark');
  } finally {
    await app.close();
  }
});
