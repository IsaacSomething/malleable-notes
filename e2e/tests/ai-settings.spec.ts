import fs from 'node:fs';
import type { Page } from '@playwright/test';
import { test, expect } from '../support/fixtures';
import type { App } from '../support/app';

// AI settings, as shown in the AI panel: removing an AI, and changing your mind while one is being
// connected. The app starts with the mock connected, under the name "mock".

test.use({ aiModel: 'mock-vision' });

const config = (app: App) => fs.readFileSync(`${app.home}/config.toml`, 'utf8');

async function openSettings(app: App): Promise<Page> {
  const panel = await app.openPanel();
  await panel.locator('#ai-settings').click();
  await expect(panel.locator('#settings-body')).toContainText('Your AI');
  return panel;
}

test('removing an AI takes a second click, and a double-click is not two', async ({ app }) => {
  const panel = await openSettings(app);
  const remove = panel.locator('#settings-body button.danger');

  await remove.dblclick();
  await expect(remove).toHaveText('Click again to remove');
  expect(config(app)).toContain('[agent.apis.mock]');

  await panel.waitForTimeout(800);
  await remove.click();
  await expect.poll(() => config(app)).not.toContain('[agent.apis.mock]');
});

test('cancelling while a connection is being tested connects nothing', async ({ app, mock }) => {
  const panel = await openSettings(app);
  mock.chatDelayMs = 1_500;
  const connect = async () => {
    await panel.locator('#settings-body .tile').filter({ hasText: 'Ollama' }).first().click();
    await panel.getByText('Advanced').click();
    await panel.locator('.field', { hasText: 'Address' }).locator('input').fill(mock.baseUrl);
    await panel.locator('input[list="model-options"]').fill('mock-text');
    const asked = mock.requests.length;
    await panel.getByRole('button', { name: 'Connect', exact: true }).click();
    await expect.poll(() => mock.requests.length).toBeGreaterThan(asked); // the test is under way
  };
  const nothingChanged = async () => {
    await panel.waitForTimeout(2_500); // long enough for the answer to have arrived
    expect(config(app)).toContain('preset = "mock"');
    expect(config(app)).not.toContain('[agent.apis.ollama]');
  };

  await connect();
  await panel.getByRole('button', { name: 'Cancel' }).click();
  await nothingChanged();
  await expect(panel.locator('#settings-body')).toContainText('Your AI');

  // Closing the settings is changing your mind too.
  await connect();
  await panel.keyboard.press('Escape');
  await expect(panel.locator('#settings-body')).toBeEmpty();
  await nothingChanged();

  // Left alone, it connects.
  await panel.locator('#ai-settings').click();
  await connect();
  await expect.poll(() => config(app)).toContain('preset = "ollama"');
});
