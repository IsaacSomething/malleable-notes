import fs from 'node:fs';
import { test, expect } from '../support/fixtures';

// Help, App Size and Usage…: how much memory the app uses and how much disk it takes, so the user can
// see how big it has grown as they keep asking the AI to build on it. The numbers come from the core
// (`usage.rs`), through the setup screen and through `app_usage` for the notes page; memory is read on
// Windows only.

interface Usage {
  taken_at_ms: number;
  cores: number;
  memory: { groups: Array<{ id: string; label: string; bytes: number; cpu_100ns: number; processes: number }>; total_bytes: number } | null;
  disk: { rows: Array<{ id: string; label: string; bytes: number; files: number; temporary?: boolean }>; total_bytes: number; notes: number };
}

const windows = process.platform === 'win32';
const row = (u: Usage, id: string) => u.disk.rows.find((r) => r.id === id);

test.describe('Size and resources', () => {
  test('the core reports memory by part and the disk the app takes, and never a path', async ({ app }) => {
    const u = await app.invoke<Usage>('app_usage', {});
    expect(u.cores).toBeGreaterThan(0);
    expect(u.taken_at_ms).toBeGreaterThan(Date.now() - 60_000);

    if (windows) {
      const groups = u.memory!.groups;
      expect(groups.map((g) => g.id)).toEqual(expect.arrayContaining(['app', 'webviews']));
      for (const g of groups) {
        expect(g.bytes, g.id).toBeGreaterThan(0);
        expect(g.processes, g.id).toBeGreaterThanOrEqual(1);
      }
      expect(u.memory!.total_bytes).toBe(groups.reduce((sum, g) => sum + g.bytes, 0));
    } else {
      expect(u.memory).toBeNull();
    }

    // A fresh home has the interface and its history, the database and the programs.
    for (const id of ['ui_files', 'ui_history', 'database', 'program']) expect(row(u, id)?.bytes, id).toBeGreaterThan(0);
    expect(row(u, 'exports')).toBeUndefined();
    expect(u.disk.total_bytes).toBe(u.disk.rows.reduce((sum, r) => sum + r.bytes, 0));

    // Sizes and counts only: nothing says where anything is kept.
    const json = JSON.stringify(u);
    expect(json).not.toContain(app.home);
    expect(json).not.toContain(app.home.replace(/\\/g, '\\\\'));
  });

  test('the disk figures are kept for a while, and Refresh measures again', async ({ app }) => {
    const first = await app.invoke<Usage>('app_usage', {});
    const files = row(first, 'ui_files')!.bytes;
    const history = row(first, 'ui_history')!.bytes;

    // The user's interface grows by 200 KB (the app commits it and reloads).
    fs.writeFileSync(app.uiFile('growth-test.txt'), 'x'.repeat(200_000));
    await app.newestVersion('[manual]');
    await app.notesReady();

    const kept = await app.invoke<Usage>('app_usage', {});
    expect(row(kept, 'ui_files')!.bytes, 'the figure from a moment ago is reused').toBe(files);

    const fresh = await app.invoke<Usage>('app_usage', { refresh: true });
    expect(row(fresh, 'ui_files')!.bytes - files).toBeGreaterThanOrEqual(200_000);
    expect(row(fresh, 'ui_history')!.bytes).toBeGreaterThan(history);
    expect(fresh.disk.total_bytes).toBeGreaterThan(first.disk.total_bytes);
  });

  test('Help, App Size and Usage shows the same details on a screen of its own', async ({ app, ui }) => {
    await app.menu('help.usage');
    await expect(ui).toHaveURL(/onboarding\.html/);
    await expect(ui.locator('h1')).toHaveText('App size and usage');
    const page = ui.locator('.page');
    const disk = ['Interface files', 'Interface history', 'Notes database', 'Program files', 'Total'];
    for (const text of disk) await expect(page, text).toContainText(text);
    await expect(page).toContainText(/\d+ notes?\./);
    if (windows) {
      for (const text of ['Memory and processor, now', 'App', 'Web views']) await expect(page, text).toContainText(text);
      // It measures every 2 s, so a processor share shows up on its own.
      await expect(page.locator('tr', { hasText: 'Web views' }).locator('td.num').nth(1)).toHaveText(/^(<1|\d+)%$/, { timeout: 15_000 });
    } else {
      await expect(page).toContainText('Memory use can only be read on Windows.');
    }
    expect(await ui.content()).not.toContain(app.home);

    // Refresh measures the disk again: a backup that appeared (where nothing is watched) shows up.
    await expect(page.locator('tr', { hasText: 'Backups' })).toHaveCount(0);
    fs.mkdirSync(`${app.home}/backups`, { recursive: true });
    fs.writeFileSync(`${app.home}/backups/notes-2026-01-01.db`, Buffer.alloc(3_000_000));
    await ui.getByRole('button', { name: 'Refresh' }).click();
    await expect(page.locator('tr', { hasText: 'Backups' }).locator('td.num')).toHaveText(/^2\.[89] MB$/, { timeout: 10_000 });

    await ui.getByRole('button', { name: 'Back to my notes' }).click();
    await app.notesReady();
  });

  test('the Help menu has it, and the keyboard reaches it', async ({ app, ui }) => {
    test.skip(!windows, 'the in-window title bar is Windows only');
    await ui.keyboard.press('Alt+h'); // the first item, Welcome Tour
    await ui.keyboard.press('ArrowDown'); // Set Up Ollama
    await ui.keyboard.press('ArrowDown'); // Keyboard Shortcuts
    await ui.keyboard.press('ArrowDown'); // App Size and Usage
    await ui.keyboard.press('Enter');
    await expect(ui).toHaveURL(/onboarding\.html/);
    await expect(ui.locator('h1')).toHaveText('App size and usage');
    await ui.getByRole('button', { name: 'Back to my notes' }).click();
    await app.notesReady();
  });
});
