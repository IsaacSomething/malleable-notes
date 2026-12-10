// AI, Local Models, the Voice part: a speech-to-text model on this computer, set up on the setup page and
// used by the notes page through notesApi.transcribe. A mock Whisper server and a little program stand in
// for Whisper; faster-whisper is looked for on the real computer.
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import type { AddressInfo } from 'node:net';
import type { Page } from '@playwright/test';
import { test, expect } from '../support/fixtures';
import { App } from '../support/app';

const config = (app: App) => fs.readFileSync(path.join(app.home, 'config.toml'), 'utf8');

/** A Whisper server of the kind speaches or faster-whisper-server is: it keeps what it was sent. */
async function whisperServer(options: { refuse?: boolean } = {}) {
  const bodies: Buffer[] = [];
  const server = http.createServer((req, res) => {
    const chunks: Buffer[] = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => {
      if (req.method !== 'POST' || req.url !== '/v1/audio/transcriptions') {
        res.statusCode = 404;
        return res.end('no such page');
      }
      bodies.push(Buffer.concat(chunks));
      if (options.refuse) {
        res.statusCode = 404;
        return res.end("model 'small' is not installed");
      }
      res.setHeader('content-type', 'application/json');
      res.end(JSON.stringify({ text: ' hello from whisper ' }));
    });
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  return { url, bodies, close: () => new Promise((resolve) => server.close(resolve)) };
}

/** Open AI, Local Models and wait for the voice part. */
async function openLocalModels(app: App): Promise<Page> {
  const screen = app.main();
  await app.menu('ai.local_models');
  await expect(screen).toHaveURL(/onboarding\.html/);
  await expect(screen.locator('#voice-model')).toBeVisible();
  return screen;
}

async function addServer(screen: Page, url: string, model = 'small') {
  const voice = screen.locator('#voice-model');
  await voice.getByRole('button', { name: /Whisper server/ }).click();
  await voice.locator('#voice-server-address').fill(url);
  await voice.locator('#voice-server-model').fill(model);
  await voice.getByRole('button', { name: 'Test and use' }).click();
}

async function backToNotes(app: App) {
  await app.main().getByRole('button', { name: 'Back to my notes' }).click();
  await app.notesReady();
}

/** A setup operation, as the setup page itself makes it (with the key from its address). */
function setupCall<T = any>(app: App, op: string, args: Record<string, unknown> = {}): Promise<T> {
  const key = new URL(app.main().url()).searchParams.get('key')!;
  return app.invoke<T>('setup_call', { op, args, key });
}

/** In the notes page: a tenth of a second of silence as a WAV (16 kHz, mono, 16-bit), handed to notesApi.transcribe. */
const TRANSCRIBE_A_FEW_SAMPLES = () => {
  const n = 1600;
  const view = new DataView(new ArrayBuffer(44 + n * 2));
  [...'RIFF'].forEach((c, i) => view.setUint8(i, c.charCodeAt(0)));
  view.setUint32(4, 36 + n * 2, true);
  [...'WAVEfmt '].forEach((c, i) => view.setUint8(8 + i, c.charCodeAt(0)));
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, 16000, true);
  view.setUint32(28, 32000, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  [...'data'].forEach((c, i) => view.setUint8(36 + i, c.charCodeAt(0)));
  view.setUint32(40, n * 2, true);
  return (window as any).notesApi.transcribe(new Blob([view], { type: 'audio/wav' }));
};

/** What the guidelines tell an AI to build: a WAV from the microphone, taken at 16 kHz, handed to notesApi.transcribe. */
const RECORD_AND_TRANSCRIBE = async () => {
  const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
  const ctx = new AudioContext({ sampleRate: 16000 });
  const source = ctx.createMediaStreamSource(stream);
  const chunks: Float32Array[] = [];
  const tap = ctx.createScriptProcessor(4096, 1, 1);
  tap.onaudioprocess = (e) => chunks.push(new Float32Array(e.inputBuffer.getChannelData(0)));
  source.connect(tap);
  tap.connect(ctx.destination);
  await new Promise((resolve) => setTimeout(resolve, 1500));
  stream.getTracks().forEach((t) => t.stop());
  tap.disconnect();
  source.disconnect();
  const rate = ctx.sampleRate;
  await ctx.close();
  const n = chunks.reduce((a, c) => a + c.length, 0);
  const view = new DataView(new ArrayBuffer(44 + n * 2));
  [...'RIFF'].forEach((c, i) => view.setUint8(i, c.charCodeAt(0)));
  view.setUint32(4, 36 + n * 2, true);
  [...'WAVEfmt '].forEach((c, i) => view.setUint8(8 + i, c.charCodeAt(0)));
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, rate, true);
  view.setUint32(28, rate * 2, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  [...'data'].forEach((c, i) => view.setUint8(36 + i, c.charCodeAt(0)));
  view.setUint32(40, n * 2, true);
  let at = 44;
  for (const chunk of chunks) {
    for (const s of chunk) {
      view.setInt16(at, Math.max(-1, Math.min(1, s)) * 0x7fff, true);
      at += 2;
    }
  }
  const text = await (window as any).notesApi.transcribe(new Blob([view], { type: 'audio/wav' }));
  return { text, samples: n, rate };
};

test.describe('Local models: voice', () => {
  test('a Whisper server is tried, saved, used by the notes page, and removed', async ({ app, ui }) => {
    test.setTimeout(120_000);
    const server = await whisperServer();
    try {
      // Nothing is set up yet: the page can see that, and a request gets a sentence it can show.
      expect(await ui.evaluate(() => (window as any).appStatus.get().then((s: any) => s.voice))).toBeNull();
      const none = await ui.evaluate(() =>
        (window as any).notesApi
          .transcribe(new Blob([new Uint8Array(100)], { type: 'audio/wav' }))
          .then(() => 'worked', (e: unknown) => String(e)),
      );
      expect(none).toContain('No speech-to-text model is set up');

      const screen = await openLocalModels(app);
      await addServer(screen, server.url);
      const voice = screen.locator('#voice-model');
      await expect(voice.locator('.panel.found').first()).toContainText('In use: Whisper server · small', { timeout: 30_000 });
      expect(config(app)).toMatch(/\[voice\]\s+kind = "server"[\s\S]*base_url = "http:\/\/127\.0\.0\.1:\d+"/);
      expect(server.bodies).toHaveLength(1); // the try on a second of silence
      expect(server.bodies[0].toString('latin1')).toContain('name="model"\r\n\r\nsmall');

      await backToNotes(app);
      expect((await ui.evaluate(() => (window as any).appStatus.get())).voice).toEqual({ label: 'Whisper server · small' });
      expect(await ui.evaluate(TRANSCRIBE_A_FEW_SAMPLES)).toBe('hello from whisper');
      expect(server.bodies).toHaveLength(2);

      // The choice is kept, and the screen shows it again.
      const again = await openLocalModels(app);
      const mine = again.locator('#voice-model .panel.found').first();
      await expect(mine).toContainText('In use: Whisper server · small');
      const remove = again.locator('#voice-model').getByRole('button', { name: 'Remove' });
      await remove.click();
      await expect(remove).toHaveText('Click again to remove');
      await again.waitForTimeout(800); // not in the same instant as the first click
      await remove.click();
      await expect(again.locator('#voice-model').getByText('In use:')).toHaveCount(0);
      expect(config(app)).not.toContain('[voice]');
    } finally {
      await server.close();
    }
  });

  test('a server that refuses is not saved, and says why', async ({ app }) => {
    const server = await whisperServer({ refuse: true });
    try {
      const screen = await openLocalModels(app);
      await addServer(screen, server.url);
      await expect(screen.locator('#voice-model .status.bad')).toContainText("model 'small' is not installed", { timeout: 30_000 });
      expect(config(app)).not.toContain('[voice]');
      await expect(screen.locator('#voice-model').getByText('In use:')).toHaveCount(0);
    } finally {
      await server.close();
    }
  });

  test('a server that is not on this computer is refused', async ({ app }) => {
    const screen = await openLocalModels(app);
    await addServer(screen, 'https://api.openai.com');
    await expect(screen.locator('#voice-model .status.bad')).toContainText('has to be on this computer', { timeout: 30_000 });
    expect(config(app)).not.toContain('[voice]');
  });

  test('a program is run for each recording, gets the file where {file} is, and the recording is deleted', async ({ app, ui }) => {
    test.setTimeout(120_000);
    const script = test.info().outputPath('whisper-stand-in.js');
    const report = test.info().outputPath('report.txt');
    fs.writeFileSync(
      script,
      `const fs = require('fs');
const [file, report] = process.argv.slice(2);
const size = fs.statSync(file).size;
fs.writeFileSync(report, file);
console.log('héllo wörld, ' + size + ' bytes');
`,
    );
    const screen = await openLocalModels(app);
    const voice = screen.locator('#voice-model');
    await voice.getByRole('button', { name: /A program/ }).click();
    await voice.locator('#voice-command-program').fill(process.execPath);
    await voice.locator('#voice-command-args').fill(`"${script}" {file} "${report}"`);
    await voice.getByRole('button', { name: 'Test and use' }).click();
    await expect(voice.locator('.panel.found').first()).toContainText('In use: node', { timeout: 60_000 });
    expect(config(app)).toContain('kind = "command"');
    expect(config(app)).toContain('{file}');

    await backToNotes(app);
    // 44 bytes of header and 1600 samples of two bytes each
    expect(await ui.evaluate(TRANSCRIBE_A_FEW_SAMPLES)).toBe('héllo wörld, 3244 bytes');
    const file = fs.readFileSync(report, 'utf8');
    expect(path.dirname(path.dirname(file))).toBe(path.join(app.home, 'voice'));
    expect(fs.existsSync(file)).toBe(false); // the recording is deleted once it has been read
  });

  test('faster-whisper is looked for on this computer, and a model that is not downloaded is not used', async ({ app }) => {
    test.setTimeout(120_000);
    const screen = await openLocalModels(app);
    const voice = screen.locator('#voice-model');
    const found = await setupCall<{ python_found: boolean; python: string; cached: string[] }>(app, 'voice_detect');
    if (!found.python) {
      // This computer has no faster-whisper: the screen says so, and what to type.
      const panel = voice.locator('.panel.found').filter({ hasText: 'faster-whisper' });
      await expect(panel).toContainText('not found', { timeout: 60_000 });
      await expect(panel.locator('code')).toContainText('pip install faster-whisper');
      return;
    }
    const names = ['tiny', 'base', 'small', 'medium', 'large-v3-turbo', 'large-v3'];
    await expect(voice.locator('#fw-model option')).toHaveCount(6, { timeout: 60_000 });
    for (const name of found.cached.filter((n) => names.includes(n))) {
      await expect(voice.locator('#fw-model option', { hasText: `${name} (downloaded)` })).toHaveCount(1);
    }
    const missing = names.find((n) => !found.cached.includes(n));
    if (!missing) return; // every model is here, so there is no missing one to try
    await voice.locator('#fw-model').selectOption(missing);
    await expect(voice.locator('code')).toContainText(`download_model('${missing}')`);
    await voice.locator('#fw-use').click();
    await expect(voice.locator('.status.bad')).toContainText(`The model “${missing}” is not on this computer yet`, { timeout: 90_000 });
    expect(config(app)).not.toContain('[voice]');
  });

  // Uses whatever Whisper model this computer really has (the smallest), so it is skipped where there is none.
  test('a faster-whisper model that is downloaded is tried, saved and used by the notes page', async ({ app, ui }) => {
    test.setTimeout(240_000);
    const screen = await openLocalModels(app);
    const found = await setupCall<{ python: string | null; cached: string[] }>(app, 'voice_detect');
    const order = ['tiny', 'base', 'small', 'medium', 'large-v3-turbo', 'large-v3'];
    const model = order.find((name) => found.cached.includes(name));
    test.skip(!found.python || !model, 'this computer has no faster-whisper with a downloaded model');
    const voice = screen.locator('#voice-model');
    await voice.locator('#fw-model').selectOption(model!);
    await voice.locator('#fw-use').click();
    // The first try loads the model, and on a computer whose graphics card can't be used falls back to the processor.
    await expect(voice.locator('.panel.found').first()).toContainText(`In use: faster-whisper · ${model}`, { timeout: 180_000 });
    expect(config(app)).toMatch(new RegExp(`\\[voice\\]\\s+kind = "faster-whisper"[\\s\\S]*model = "${model}"`));

    await backToNotes(app);
    expect(await ui.evaluate(() => (window as any).appStatus.get().then((s: any) => s.voice))).toEqual({ label: `faster-whisper · ${model}` });
    // A tenth of a second of silence has nothing to write down, and that is an answer, not an error.
    expect(await ui.evaluate(TRANSCRIBE_A_FEW_SAMPLES)).toBe('');
  });

  test('only the setup page can choose the model: the notes page cannot, whatever it asks', async ({ app }) => {
    const args = { kind: 'command', command: 'calc.exe' };
    for (const op of ['voice_save', 'voice_test', 'voice_get', 'voice_remove', 'voice_detect']) {
      await expect(app.invoke('setup_call', { op, args }), op).rejects.toThrow(/only available on the setup screen/);
    }
    expect(config(app)).not.toContain('[voice]');
  });
});

test.describe('Local models: a microphone', () => {
  test('a page can record 16 kHz sound and have it turned into text, the way the guidelines say', async () => {
    test.setTimeout(150_000);
    const server = await whisperServer();
    const app = await App.launch({ browserArgs: '--use-fake-device-for-media-stream --use-fake-ui-for-media-stream' });
    try {
      const screen = await openLocalModels(app);
      await addServer(screen, server.url);
      await expect(screen.locator('#voice-model .panel.found').first()).toContainText('In use:', { timeout: 30_000 });
      await backToNotes(app);
      server.bodies.length = 0;

      const heard = await app.main().evaluate(RECORD_AND_TRANSCRIBE);
      expect(heard.text).toBe('hello from whisper');
      expect(heard.rate).toBe(16000);
      expect(heard.samples).toBeGreaterThan(16000); // more than a second of it
      expect(server.bodies).toHaveLength(1);
      const sent = server.bodies[0].toString('latin1');
      expect(sent).toContain('RIFF');
      expect(sent).toContain('WAVEfmt ');
    } finally {
      await app.close();
      await server.close();
    }
  });
});
