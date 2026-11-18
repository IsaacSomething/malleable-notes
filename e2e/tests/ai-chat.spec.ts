import fs from 'node:fs';
import { test, expect, addFiles, sendMessage } from '../support/fixtures';

// The app is connected to the mock Ollama server (support/mock-ollama.ts), which answers with
// scripted replies, so the whole loop runs for real: panel, core, built-in agent, the app's own
// tools, hot reload and undo.
test.describe('AI panel, with an AI connected', () => {
  test.use({ aiModel: 'mock-vision' });

  test('Model & level shows as a ghost while the AI starts, then becomes the real button', async ({ app, mock }) => {
    mock.tagsDelayMs = 2_500; // a slow model list keeps the AI "starting" for a moment
    const panel = await app.openPanel();
    const button = panel.locator('#model-btn');
    await expect(button).toHaveClass(/loading/);
    await expect(button).toBeDisabled();
    await expect(button).not.toHaveClass(/loading/, { timeout: 20_000 });
    await expect(button).toBeEnabled();
    await expect(button).toHaveText('Model & level');
    await expect(panel.locator('#status')).toContainText('ready');
  });

  test('a model picked in Model & level is used and remembered', async ({ app }) => {
    const panel = await app.openPanel();
    await panel.locator('#model-btn').click();
    const select = panel.locator('#model-pane select');
    await expect(select).toHaveValue('mock-vision');
    await select.selectOption('mock-text');
    await expect(panel.locator('#status')).toContainText('mock-text');
    await expect.poll(() => fs.readFileSync(`${app.home}/config.toml`, 'utf8')).toContain('model = "mock-text"');
  });

  test('a reply streams in and is shown formatted', async ({ app, mock }) => {
    const panel = await app.openPanel();
    await sendMessage(panel, 'Hello there');
    await expect(panel.locator('.msg.user')).toContainText('Hello there');
    const reply = panel.locator('.msg.agent').last();
    await expect(reply.locator('strong')).toHaveText('Done.');
    await expect(reply.locator('li')).toHaveText(['one thing', 'another thing']);
    await expect(reply.locator('code')).toHaveText('index.html');
    await expect(panel.locator('#send')).toBeEnabled();
    expect(mock.lastUserMessage()?.content).toBe('Hello there');
  });

  test('the AI changes the UI with its tools, and one undo takes the request back', async ({ app, ui, mock }) => {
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
    await sendMessage(panel, 'Rename the window');
    await expect(panel.locator('.tool .state')).toHaveText('done', { timeout: 30_000 });
    await expect(panel.locator('.msg.agent').last()).toContainText('I renamed the window.');
    await expect(ui).toHaveTitle('Notes, by the AI');
    // The request is folded into one undo step before the AI is "ready" again.
    await expect(panel.locator('#status')).toContainText('ready');

    await app.notesReady();
    await ui.keyboard.press('Control+Shift+Z');
    await expect(ui).toHaveTitle('Notes');
  });

  test('a picture goes with the message to a model that can see', async ({ app, mock }) => {
    const panel = await app.openPanel();
    await expect(panel.locator('#model-btn')).toBeEnabled(); // started, so it knows the model can see
    await addFiles(panel, 'drop', [{ name: 'mockup.png', type: 'image/png' }]);
    await expect(panel.locator('.thumb')).toHaveCount(1);
    await sendMessage(panel, 'Make it look like this');
    await expect(panel.locator('.msg.user img')).toHaveCount(1);
    await expect(panel.locator('.thumb')).toHaveCount(0);
    await expect(panel.locator('.msg.agent').last().locator('strong')).toHaveText('Done.');

    const sent = mock.lastUserMessage()!;
    expect(sent.content).toBe('Make it look like this');
    expect(sent.images).toHaveLength(1);
    expect(Buffer.from(sent.images![0], 'base64').subarray(1, 4).toString()).toBe('PNG');
  });
});

test.describe('AI panel, with a model that cannot see pictures', () => {
  test.use({ aiModel: 'mock-text' });

  test('pictures are refused before anything is sent, and given back', async ({ app, mock }) => {
    const panel = await app.openPanel();
    await expect(panel.locator('#model-btn')).toBeEnabled(); // started, so it knows the model is blind
    await addFiles(panel, 'drop', [{ name: 'mockup.png', type: 'image/png' }]);
    await sendMessage(panel, 'What is in this picture?');
    await expect(panel.locator('.msg.error')).toContainText("can't see images");
    await expect(panel.locator('#input')).toHaveValue('What is in this picture?');
    await expect(panel.locator('.thumb')).toHaveCount(1);
    expect(mock.requests).toHaveLength(0);
  });
});
