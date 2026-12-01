import { isRunning } from '../support/app';
import { test, expect, sendMessage } from '../support/fixtures';

// While the AI starts, the AI panel shows the start where the conversation goes (shell/command-bar.js,
// src-tauri/src/acp/startup.rs): its steps and their times, and under Details what was run and what
// the agent printed. A start that fails stays on screen with its error.

test.describe('The AI starting: an API provider', () => {
  test.use({ aiModel: 'mock-vision' });

  test('shows its steps in place of the conversation until the AI is ready', async ({ app, mock }) => {
    mock.tagsDelayMs = 2_500; // a slow model list keeps the AI starting for a moment
    const panel = await app.openPanel();
    const screen = panel.locator('#startup');
    await expect(screen).toBeVisible();
    await expect(panel.locator('#log')).toBeHidden();
    await expect(screen.locator('h1')).toContainText('Starting Mock AI');
    const steps = screen.locator('.step');
    await expect(steps.nth(0)).toContainText('Connecting the app’s tools');
    await expect(steps.nth(0)).toHaveClass(/done/);
    await expect(steps.nth(1)).toContainText('Asking Mock AI for its models');
    await expect(steps.nth(1)).toHaveClass(/running/);
    await expect(panel.locator('#input')).toBeEditable(); // the text box can be used meanwhile

    // Ready: the conversation is back, and the header's status shows how the start went.
    await expect(screen).toBeHidden({ timeout: 20_000 });
    await expect(panel.locator('#log')).toBeVisible();
    await panel.locator('#status').click();
    await expect(screen).toBeVisible();
    await expect(screen.locator('h1')).toContainText('started');
    await expect(steps).toHaveCount(2);
    await expect(steps.nth(1)).toHaveClass(/done/);
    await expect(steps.nth(1)).toContainText(/\d+ models?/);
    await screen.getByRole('button', { name: 'Close' }).click();
    await expect(screen).toBeHidden();
    await expect(panel.locator('#log')).toBeVisible();
  });

  test('a message sent while it starts waits for it, with the step in the working line', async ({ app, mock }) => {
    mock.tagsDelayMs = 3_000;
    const panel = await app.openPanel();
    await expect(panel.locator('#startup')).toBeVisible();
    await sendMessage(panel, 'Hello there');
    await expect(panel.locator('#startup')).toBeHidden();
    await expect(panel.locator('.msg.user')).toContainText('Hello there');
    await expect(panel.locator('.working-word')).toContainText('Asking Mock AI for its models');
    await expect(panel.locator('.msg.agent').last()).toBeVisible({ timeout: 20_000 });
    expect(mock.lastUserMessage()?.content).toBe('Hello there');
  });
});

test.describe('The AI starting: a command-line agent that never answers', () => {
  test.use({ cliAgent: 'hang' });

  test('shows what was run and what it printed, and New session ends the stuck agent', async ({ app }) => {
    const panel = await app.openPanel();
    const screen = panel.locator('#startup');
    const steps = screen.locator('.step');
    await expect(steps.nth(0)).toContainText('Starting the program');
    await expect(steps.nth(0)).toHaveClass(/done/);
    await expect(steps.nth(1)).toContainText('Waiting for the agent to answer');
    await expect(steps.nth(1)).toHaveClass(/running/);
    await screen.locator('summary').click();
    await expect(screen.locator('.facts')).toContainText('mock-agent.js');
    await expect(screen.locator('.output')).toContainText('mock-agent: downloading the agent');

    await expect.poll(() => app.agentPids().length).toBe(1);
    const first = app.agentPids()[0];
    await panel.locator('#new-session').click();
    await expect
      .poll(() => first.some(isRunning), { message: 'the stuck agent and its helper to end' })
      .toBe(false);
    await expect.poll(() => app.agentPids().length, { message: 'a fresh agent to start' }).toBe(2);
    await expect(steps.nth(1)).toHaveClass(/running/);
  });
});

test.describe('The AI starting: a command-line agent that fails', () => {
  test.use({ cliAgent: 'broken' });

  test('stays on screen with the error, the step and what it printed, and can be tried again', async ({ app }) => {
    const panel = await app.openPanel();
    const screen = panel.locator('#startup');
    await expect(screen.locator('h1')).toContainText('couldn’t start', { timeout: 20_000 });
    await expect(screen.locator('.step.failed')).toContainText('Waiting for the agent to answer');
    await expect(screen.locator('details')).toHaveAttribute('open', '');
    await expect(screen.locator('.output')).toContainText('mock-agent: could not find its settings');

    // Try again starts it afresh; it fails the same way, and each failure is also in the conversation.
    await screen.getByRole('button', { name: 'Try again' }).click();
    await expect(panel.locator('.msg.error')).toHaveCount(2, { timeout: 20_000 });
    await expect(screen.locator('h1')).toContainText('couldn’t start');

    await screen.getByRole('button', { name: 'Close' }).click();
    await expect(screen).toBeHidden();
    await expect(panel.locator('.msg.error').last()).toBeVisible();
  });
});
