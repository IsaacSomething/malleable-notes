// Closing the app: the window goes at once, what was typed is still saved behind it, and starting
// the app again while it closes keeps it. Windows only: it asks the system whether the window shows.
import { spawn, spawnSync } from 'node:child_process';
import { DatabaseSync } from 'node:sqlite';
import path from 'node:path';
import { test, expect } from '../support/fixtures';
import { APP_EXE, type App } from '../support/app';

test.skip(process.platform !== 'win32', 'asks Windows whether the window is showing');

/**
 * PowerShell that defines `ShowsWindow(pid)`: whether the process has a visible "Tauri Window".
 * `Process.MainWindowHandle` can't be used: the app also owns two invisible helper windows that
 * Windows counts as visible, so it reports a main window until the process is gone.
 */
const SHOWS_WINDOW = `
Add-Type @"
using System; using System.Text; using System.Runtime.InteropServices;
public class W {
  delegate bool P(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(P p, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  public static bool Shows(uint pid) {
    bool shows = false;
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid && IsWindowVisible(h)) { var c = new StringBuilder(256); GetClassName(h, c, 256); if (c.ToString() == "Tauri Window") shows = true; }
      return true;
    }, IntPtr.Zero);
    return shows;
  }
}
"@
`;

/** Whether the app's window is on screen. */
function windowShowing(pid: number): boolean {
  const out = spawnSync('powershell', ['-NoProfile', '-Command', `${SHOWS_WINDOW}; [W]::Shows(${pid})`], { encoding: 'utf8' });
  return out.stdout.trim() === 'True';
}

/**
 * Watches the app from a PowerShell of its own, so that the moment the window goes can be told to
 * within a few milliseconds (starting a PowerShell for each look takes longer than that). It
 * prints `visible` once the window shows, then `hidden <ms>` and `exited <ms>` as Unix times.
 */
function watch(pid: number) {
  const script = `${SHOWS_WINDOW}
$now = { [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() }
$seen = $false; $hidden = $false
while ($true) {
  $p = Get-Process -Id ${pid} -ErrorAction SilentlyContinue
  if (-not $p) { Write-Output ('exited ' + (& $now)); break }
  $shows = [W]::Shows(${pid})
  if ($shows -and -not $seen) { $seen = $true; Write-Output 'visible' }
  if ($seen -and -not $shows -and -not $hidden) { $hidden = $true; Write-Output ('hidden ' + (& $now)) }
  Start-Sleep -Milliseconds 10
}`;
  const proc = spawn('powershell', ['-NoProfile', '-Command', script], { stdio: ['ignore', 'pipe', 'ignore'] });
  const lines: string[] = [];
  proc.stdout!.on('data', (d) => lines.push(...String(d).split(/\r?\n/).filter(Boolean)));
  const at = (word: string) => {
    const line = lines.find((l) => l.startsWith(word + ' '));
    return line ? Number(line.split(' ')[1]) : null;
  };
  return { lines, at, stop: () => proc.kill() };
}

/** The text of the notes as the database file has it, running app or not. */
function bodies(app: App): string[] {
  const db = new DatabaseSync(path.join(app.home, 'notes.db'), { readOnly: true });
  try {
    return (db.prepare('SELECT body FROM items ORDER BY created_at').all() as any[]).map((r) => r.body);
  } finally {
    db.close();
  }
}

/** Ask the window to close, as Alt+F4 does (without /F, taskkill sends WM_CLOSE). */
const askToClose = (app: App) => spawnSync('taskkill', ['/pid', String(app.proc.pid)]);

test.describe('Closing the app', () => {
  test('the window is gone at once, and the app finishes behind it', async ({ app, ui }) => {
    await ui.locator('.notes').waitFor();
    const watcher = watch(app.proc.pid!);
    try {
      await expect.poll(() => watcher.lines.includes('visible'), { message: 'the window to show' }).toBe(true);
      const asked = Date.now();
      askToClose(app);
      await expect.poll(() => app.proc.exitCode, { timeout: 15_000, message: 'the app to close' }).not.toBeNull();
      await expect.poll(() => watcher.at('exited'), { message: 'the watcher to see the app end' }).not.toBeNull();
      const hidden = watcher.at('hidden')! - asked;
      const exited = watcher.at('exited')! - asked;
      console.log(`window hidden ${hidden} ms after the close was asked, app ended after ${exited} ms`);
      expect(hidden).toBeLessThan(400);
      expect(exited).toBeGreaterThan(hidden);
    } finally {
      watcher.stop();
    }
  });

  test('what was typed is saved though the window is already gone', async ({ app, ui }) => {
    await ui.keyboard.press('Control+n');
    await ui.locator('.title-input').fill('Draft');
    await ui.locator('.body-input > div').fill('typed just before closing');
    askToClose(app);
    await expect.poll(() => app.proc.exitCode, { timeout: 15_000, message: 'the app to close' }).not.toBeNull();
    expect(bodies(app)).toEqual(['typed just before closing']);
  });

  test('starting the app again while it closes keeps it open, with its window', async ({ app, ui }) => {
    await ui.keyboard.press('Control+n');
    await ui.locator('.title-input').fill('Draft');
    await ui.locator('.body-input > div').fill('typed before the second start');
    askToClose(app);
    // What a double-click on the icon does: a second copy that hands over to the running one.
    const second = spawn(APP_EXE, [], {
      env: { ...process.env, MALLEABLE_NOTES_HOME: app.home },
      stdio: 'ignore',
    });
    await new Promise((r) => second.once('exit', r));
    await new Promise((r) => setTimeout(r, 3_000)); // longer than the close would have taken
    expect(app.proc.exitCode, 'the app should still be running').toBeNull();
    await expect.poll(() => windowShowing(app.proc.pid!), { message: 'the window to come back' }).toBe(true);
    // The page was told it was going, so it was loaded again; the notes are all there.
    const page = app.main();
    await expect(page.locator('.notes')).toBeVisible();
    await expect(page.locator('.note-row', { hasText: 'Draft' })).toHaveCount(1);
    expect(bodies(app)).toEqual(['typed before the second start']);
  });
});
