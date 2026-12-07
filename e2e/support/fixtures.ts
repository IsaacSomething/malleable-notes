// Test fixtures: every test gets its own app (`app`, with the notes page as `ui`) and a mock Ollama
// server (`mock`). `test.use({ aiModel: 'mock-vision' })` connects the app to the mock; without it
// no AI is connected. `test.use({ firstRun: true })` starts on the welcome screens.
import { test as base, expect, type Page } from '@playwright/test';
import { App } from './app';
import { MockOllama } from './mock-ollama';

export interface Options {
  firstRun: boolean;
  /** `mock-vision` (can see images), `mock-text` (can't), or null for no AI. */
  aiModel: string | null;
  /** Connect the mock command-line AI (support/mock-agent.js) instead: it ignores Stop, obeys it, never answers, or fails to start. */
  cliAgent: 'stubborn' | 'polite' | 'editor' | 'asker' | 'hang' | 'broken' | null;
  /** What the user chose under "Your notes" (null: the default, ask). */
  notesAccess: 'allow' | 'deny' | null;
}

export const test = base.extend<Options & { mock: MockOllama; app: App; ui: Page }>({
  firstRun: [false, { option: true }],
  aiModel: [null, { option: true }],
  cliAgent: [null, { option: true }],
  notesAccess: [null, { option: true }],

  mock: async ({}, use) => {
    const mock = new MockOllama([{ name: 'mock-vision', vision: true }, { name: 'mock-text' }]);
    await mock.start();
    await use(mock);
    await mock.stop();
  },

  app: async ({ firstRun, aiModel, cliAgent, notesAccess, mock }, use, testInfo) => {
    const app = await App.launch({
      firstRun,
      ai: aiModel ? { baseUrl: mock.baseUrl, model: aiModel } : undefined,
      cliAgent: cliAgent ? { mode: cliAgent } : undefined,
      notesAccess: notesAccess ?? undefined,
    });
    try {
      await use(app);
    } finally {
      // What the window looked like at the end: in the HTML report and in UI mode's Attachments.
      // (A test may have quit the app, so there may be no window left to look at.)
      const shot = await Promise.resolve()
        .then(() => app.main().screenshot({ timeout: 5_000 }))
        .catch(() => null);
      if (shot) await testInfo.attach('main window', { body: shot, contentType: 'image/png' });
      const panelOpen = await Promise.resolve()
        .then(() => app.dockWidth())
        .then((w) => w > 0, () => false);
      const panel = app.context.pages().find((p) => p.url().includes('command-bar'));
      if (panel && panelOpen) {
        const shot = await panel.screenshot({ timeout: 5_000 }).catch(() => null);
        if (shot) await testInfo.attach('AI panel', { body: shot, contentType: 'image/png' });
      }
      await app.close();
    }
  },

  ui: async ({ app }, use) => {
    await use(app.main());
  },
});

export { expect };

export interface FakeFile {
  name: string;
  type: string;
}

/**
 * Put files on the AI panel the way a user would: `paste` is Ctrl+V of a copied picture, `drop` is a
 * drag from the desktop. Pictures are small generated PNGs; anything else is a little text file.
 */
export async function addFiles(panel: Page, how: 'paste' | 'drop', files: FakeFile[]): Promise<void> {
  await panel.evaluate(
    async ([how, files]) => {
      const data = new DataTransfer();
      for (const f of files) {
        if (f.type.startsWith('image/')) {
          const canvas = document.createElement('canvas');
          canvas.width = 64;
          canvas.height = 40;
          const ctx = canvas.getContext('2d')!;
          ctx.fillStyle = '#3b82f6';
          ctx.fillRect(0, 0, 64, 40);
          ctx.fillStyle = '#ffffff';
          ctx.fillRect(8, 8, 30, 10);
          const blob = await new Promise<Blob>((resolve) => canvas.toBlob((b) => resolve(b!), 'image/png'));
          data.items.add(new File([blob], f.name, { type: f.type }));
        } else {
          data.items.add(new File(['just some text'], f.name, { type: f.type }));
        }
      }
      if (how === 'paste') {
        document.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }));
      } else {
        const target = document.getElementById('log')!;
        target.dispatchEvent(new DragEvent('dragover', { dataTransfer: data, bubbles: true, cancelable: true }));
        target.dispatchEvent(new DragEvent('drop', { dataTransfer: data, bubbles: true, cancelable: true }));
      }
    },
    [how, files] as const,
  );
}

/** Type a message in the AI panel and send it with Enter. */
export async function sendMessage(panel: Page, text: string): Promise<void> {
  await panel.locator('#input').fill(text);
  await panel.locator('#input').press('Enter');
}
