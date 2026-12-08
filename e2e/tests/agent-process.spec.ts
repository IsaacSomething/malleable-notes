import fs from 'node:fs';
import path from 'node:path';
import { isRunning } from '../support/app';
import { test, expect, sendMessage } from '../support/fixtures';

// A command-line AI is a separate program (often `npx` starting `node`). These tests use a stand-in
// for one (support/mock-agent.js) that starts a helper process of its own, does not quit when its
// input closes, and either ignores Stop or obeys it. They cover FIXES.md #9 (an AI that ignores Stop
// must not leave the panel waiting forever) and #3 (no AI process outlives the app).

/** The process ids of the first start of the mock AI. */
const firstStart = (pids: number[][]) => pids[0] ?? [];

test.describe('A command-line AI that ignores Stop', () => {
  test.use({ cliAgent: 'stubborn' });

  test('is given a moment, then dropped, and the next message starts it again', async ({ app }) => {
    const panel = await app.openPanel();
    await expect(panel.locator('#status')).toContainText('ready');
    await sendMessage(panel, 'Do something slow');
    await expect(panel.locator('.msg.agent').last()).toContainText('Working on it');
    await expect(panel.locator('#status')).toContainText('working');

    await panel.locator('#input').press('Escape');
    // It is given a moment to stop by itself first.
    await new Promise((r) => setTimeout(r, 2_000));
    await expect(panel.locator('#status')).toContainText('working');
    await expect(panel.locator('#send')).toBeDisabled();

    // Then it is dropped: the panel is free again and says what happened.
    await expect(panel.locator('.msg.notice', { hasText: 'Stopped.' })).toBeVisible({ timeout: 30_000 });
    await expect(panel.locator('.msg.notice', { hasText: 'did not stop' })).toBeVisible();
    await expect(panel.locator('#send')).toBeEnabled();
    await expect(panel.locator('#status')).toContainText('idle');

    // The AI that would not stop is gone, with the helper it had started.
    const first = firstStart(app.agentPids());
    expect(first).toHaveLength(2);
    await expect.poll(() => first.some(isRunning), { message: 'the dropped AI and its helper to end' }).toBe(false);

    // Nothing is stuck: the next message starts a fresh AI.
    await sendMessage(panel, 'Try again');
    await expect(panel.locator('.msg.agent', { hasText: 'Working on it' })).toHaveCount(2);
    expect(app.agentPids()).toHaveLength(2);
  });
});

test.describe('A command-line AI that obeys Stop', () => {
  test.use({ cliAgent: 'polite' });

  test('stops at once and is kept for the next message', async ({ app }) => {
    const panel = await app.openPanel();
    await expect(panel.locator('#status')).toContainText('ready');
    await sendMessage(panel, 'Do something slow');
    await expect(panel.locator('.msg.agent').last()).toContainText('Working on it');
    await panel.locator('#input').press('Escape');
    await expect(panel.locator('.msg.notice', { hasText: 'Stopped.' })).toBeVisible({ timeout: 5_000 });
    await expect(panel.locator('#status')).toContainText('ready');
    await expect(panel.locator('#send')).toBeEnabled();
    await expect(panel.locator('.msg.notice', { hasText: 'did not stop' })).toHaveCount(0);
    // It had changed nothing, so there is nothing to ask about.
    await expect(panel.locator('#stopped-pane')).toBeHidden();

    // The same AI answers the next message: it was not restarted.
    await sendMessage(panel, 'Again');
    await expect(panel.locator('.msg.agent', { hasText: 'Working on it' })).toHaveCount(2);
    expect(app.agentPids()).toHaveLength(1);
    expect(firstStart(app.agentPids()).every(isRunning)).toBe(true);
  });
});

test.describe('Stopping an AI that had already changed the app', () => {
  test.use({ cliAgent: 'editor' });

  for (const choice of ['Revert', 'Keep changes']) {
    test(`offers to revert, and ${choice} does that`, async ({ app }) => {
      const panel = await app.openPanel();
      await expect(panel.locator('#status')).toContainText('ready');
      await sendMessage(panel, 'Change something');
      await expect(panel.locator('.msg.agent').last()).toContainText('Working on it');
      await expect(panel.locator('#send')).toHaveText('Stop');
      await panel.locator('#send').click();

      const ask = panel.locator('#stopped-pane');
      await expect(ask).toBeVisible();
      await expect(ask.getByRole('button', { name: 'Keep changes' })).toBeFocused();
      expect(fs.existsSync(app.uiFile('half-done.js'))).toBe(true);

      await ask.getByRole('button', { name: choice }).click();
      await expect(ask).toBeHidden();
      await expect.poll(() => fs.existsSync(app.uiFile('half-done.js'))).toBe(choice === 'Keep changes');
      await expect(panel.locator('#send')).toHaveText('Send');
    });
  }
});

// The AI is started in the interface folder, and Windows looks for a program in the current folder
// before PATH. The stand-in is started as `cmd /c node …`, which is how the .cmd shim of an
// npm-installed agent finds Node.
test.describe('A program planted in the interface folder', () => {
  test.use({ cliAgent: 'polite' });
  test.skip(process.platform !== 'win32', 'only Windows looks for programs in the current folder');

  test('is not run in place of Node when the AI starts', async ({ app }) => {
    const marker = path.join(app.dir, 'planted-ran.txt');
    fs.writeFileSync(app.uiFile('node.cmd'), `@echo ran> "${marker}"\r\n`);
    await app.newestVersion('[manual]');
    await app.notesReady();

    const panel = await app.openPanel();
    await expect
      .poll(async () => (fs.existsSync(marker) ? 'the planted node.cmd ran' : panel.locator('#status').innerText()))
      .toContain('ready');
    expect(fs.existsSync(marker)).toBe(false);
  });
});

test.describe('Closing the app', () => {
  test.use({ cliAgent: 'stubborn' });

  test('ends the command-line AI and everything it started', async ({ app }) => {
    const panel = await app.openPanel();
    await expect(panel.locator('#status')).toContainText('ready');
    const [agent, helper] = firstStart(app.agentPids());
    expect(isRunning(agent) && isRunning(helper)).toBe(true);

    // Quit the way a user does (File, Quit), not by ending the app's whole process tree.
    const exited = new Promise((resolve) => app.proc.once('exit', resolve));
    await app.menu('file.quit');
    await exited;

    await expect
      .poll(() => [agent, helper].filter(isRunning), { message: 'the AI and its helper to end with the app' })
      .toEqual([]);
  });
});
