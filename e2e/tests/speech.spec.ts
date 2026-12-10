// AI, Local Models, the Read aloud part: a text-to-speech voice on this computer, chosen on the setup page and
// used by the notes page through notesApi.speak. A mock speech server and a little program stand in for the
// model; Kokoro is looked for on the real computer (the one installed under the real app folder, if any).
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import type { AddressInfo } from 'node:net';
import type { Page } from '@playwright/test';
import { test, expect } from '../support/fixtures';
import { App } from '../support/app';

const config = (app: App) => fs.readFileSync(path.join(app.home, 'config.toml'), 'utf8');

/** Half a second of 440 Hz as a WAV file, so there is something to decode and to play. */
function toneWav(seconds = 0.5, rate = 22050): Buffer {
  const n = Math.round(seconds * rate);
  const wav = Buffer.alloc(44 + n * 2);
  wav.write('RIFF', 0);
  wav.writeUInt32LE(36 + n * 2, 4);
  wav.write('WAVEfmt ', 8);
  wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(1, 20);
  wav.writeUInt16LE(1, 22);
  wav.writeUInt32LE(rate, 24);
  wav.writeUInt32LE(rate * 2, 28);
  wav.writeUInt16LE(2, 32);
  wav.writeUInt16LE(16, 34);
  wav.write('data', 36);
  wav.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) wav.writeInt16LE(Math.round(Math.sin((2 * Math.PI * 440 * i) / rate) * 12000), 44 + i * 2);
  return wav;
}

/** A speech server of the kind speaches or Kokoro-FastAPI is: it keeps what it was asked and answers with a tone. */
async function speechServer(options: { refuse?: boolean; delayMs?: number; mp3?: boolean } = {}) {
  const bodies: any[] = [];
  const server = http.createServer((req, res) => {
    const chunks: Buffer[] = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => {
      if (req.method === 'GET' && req.url === '/v1/audio/voices') {
        res.setHeader('content-type', 'application/json');
        return res.end(JSON.stringify({ voices: ['af_heart', 'bm_george', 'bf_emma'] }));
      }
      if (req.method !== 'POST' || req.url !== '/v1/audio/speech') {
        res.statusCode = 404;
        return res.end('no such page');
      }
      bodies.push(JSON.parse(Buffer.concat(chunks).toString()));
      if (options.refuse) {
        res.statusCode = 404;
        return res.end("model 'kokoro' is not installed");
      }
      setTimeout(() => {
        res.setHeader('content-type', options.mp3 ? 'audio/mpeg' : 'audio/wav');
        res.end(options.mp3 ? Buffer.from('ID3 this is an mp3 and not a wav file, but long enough to have a header') : toneWav());
      }, options.delayMs ?? 0);
    });
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  return { url, bodies, close: () => new Promise((resolve) => server.close(resolve)) };
}

/** Open AI, Local Models and wait for the read aloud part. */
async function openLocalModels(app: App): Promise<Page> {
  const screen = app.main();
  await app.menu('ai.local_models');
  await expect(screen).toHaveURL(/onboarding\.html/);
  await expect(screen.locator('#speech-model')).toBeVisible();
  return screen;
}

async function addServer(screen: Page, url: string, model = 'kokoro', voice = 'af_heart') {
  const speech = screen.locator('#speech-model');
  await speech.getByRole('button', { name: /Speech server/ }).click();
  await speech.locator('#speech-server-address').fill(url);
  await speech.locator('#speech-server-model').fill(model);
  await speech.locator('#speech-server-voice').fill(voice);
  await speech.getByRole('button', { name: 'Test and use' }).click();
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

/** In the setup page: note how long each sound it plays is, so a test can tell that something was played. */
const WATCH_PLAYING = () => {
  (window as any).__played = [];
  const start = AudioBufferSourceNode.prototype.start;
  AudioBufferSourceNode.prototype.start = function (...args: any[]) {
    (window as any).__played.push(this.buffer?.duration ?? 0);
    return start.apply(this, args as any);
  };
};
const played = (screen: Page) => screen.evaluate(() => (window as any).__played as number[]);

/** In the notes page: what a Read aloud button does with what notesApi.speak gives it. */
const SPEAK_AND_PLAY = async (text: string) => {
  const blob: Blob = await (window as any).notesApi.speak(text);
  const audio = new Audio(URL.createObjectURL(blob));
  await new Promise((resolve, reject) => {
    audio.onloadedmetadata = resolve;
    audio.onerror = () => reject(new Error('the page could not play what speak gave it'));
  });
  await audio.play();
  const result = { type: blob.type, size: blob.size, duration: audio.duration, playing: !audio.paused };
  audio.pause();
  URL.revokeObjectURL(audio.src);
  return result;
};

const asString = (promise: Promise<unknown>) =>
  promise.then(
    () => 'worked',
    (e: unknown) => String(e),
  );

test.describe('Local models: reading aloud', () => {
  test('a speech server is tried, heard, saved, used by the notes page, and removed', async () => {
    test.setTimeout(150_000);
    const server = await speechServer();
    // The window is told to let a page play sound without a click: the tests have no one to click.
    const app = await App.launch({ browserArgs: '--autoplay-policy=no-user-gesture-required' });
    try {
      const ui = app.main();
      // Nothing is set up yet: the page can see that, and a request gets a sentence it can show.
      expect(await ui.evaluate(() => (window as any).appStatus.get().then((s: any) => s.speech))).toBeNull();
      expect(await ui.evaluate((t) => (window as any).notesApi.speak(t).then(() => 'worked', (e: unknown) => String(e)), 'Hello')).toContain('No read-aloud voice is set up');

      const screen = await openLocalModels(app);
      await screen.evaluate(WATCH_PLAYING);
      await addServer(screen, server.url);
      const speech = screen.locator('#speech-model');
      await expect(speech.locator('.panel.found').first()).toContainText('In use: Speech server · Heart, female', { timeout: 30_000 });
      expect(config(app)).toMatch(/\[speech\]\s+kind = "server"[\s\S]*voice = "af_heart"[\s\S]*base_url = "http:\/\/127\.0\.0\.1:\d+"/);
      // The try was a sentence, and the user heard it before it was saved.
      expect(server.bodies).toHaveLength(1);
      expect(server.bodies[0]).toMatchObject({ model: 'kokoro', voice: 'af_heart', response_format: 'wav', input: 'Hello. This is how your notes will sound when they are read aloud.' });
      await expect.poll(async () => (await played(screen)).length).toBe(1);
      expect((await played(screen))[0]).toBeCloseTo(0.5, 1);
      // And again on request, from the saved voice.
      await speech.getByRole('button', { name: 'Hear it' }).click();
      await expect.poll(async () => (await played(screen)).length).toBe(2);
      expect(server.bodies).toHaveLength(2);

      await backToNotes(app);
      expect((await ui.evaluate(() => (window as any).appStatus.get())).speech).toEqual({ label: 'Speech server', voice: 'af_heart' });
      server.bodies.length = 0;

      // What a Read aloud button does: ask, get a WAV Blob, play it. The CSP lets the page play what it was handed.
      const result = await ui.evaluate(SPEAK_AND_PLAY, 'Dear diary, today I wrote a note.');
      expect(result).toMatchObject({ type: 'audio/wav', playing: true });
      expect(result.duration).toBeCloseTo(0.5, 1);
      expect(server.bodies).toEqual([{ model: 'kokoro', input: 'Dear diary, today I wrote a note.', voice: 'af_heart', response_format: 'wav', speed: 1 }]);

      // The user's voice is the default; the page may pick another the server has, and a speed.
      expect(await ui.evaluate(() => (window as any).notesApi.speechVoices())).toEqual(['af_heart', 'bm_george', 'bf_emma']);
      await ui.evaluate(() => (window as any).notesApi.speak('Again.', { voice: 'bm_george', speed: 1.5 }));
      expect(server.bodies[1]).toMatchObject({ voice: 'bm_george', speed: 1.5 });
      // A speed is held between 0.5 and 2, and a name that is not a voice's name never reaches the server.
      await ui.evaluate(() => (window as any).notesApi.speak('Fast.', { speed: 40 }));
      expect(server.bodies[2].speed).toBe(2);
      expect(await ui.evaluate((t) => (window as any).notesApi.speak(t, { voice: 'x; rm -rf' }).then(() => 'worked', (e: unknown) => String(e)), 'Hi')).toContain('a voice is named with letters');
      expect(server.bodies).toHaveLength(3);

      // Nothing to read, or too much, is said plainly.
      expect(await ui.evaluate(() => (window as any).notesApi.speak('   ').then(() => 'worked', (e: unknown) => String(e)))).toContain('nothing to read');
      expect(await ui.evaluate(() => (window as any).notesApi.speak('word '.repeat(1100)).then(() => 'worked', (e: unknown) => String(e)))).toContain('in pieces');

      // The choice is kept, and the screen shows it again.
      const again = await openLocalModels(app);
      const speech2 = again.locator('#speech-model');
      await expect(speech2.locator('.panel.found').first()).toContainText('In use: Speech server · Heart, female');
      const remove = speech2.getByRole('button', { name: 'Remove' });
      await remove.click();
      await expect(remove).toHaveText('Click again to remove');
      await again.waitForTimeout(800); // not in the same instant as the first click
      await remove.click();
      await expect(speech2.getByText('In use:')).toHaveCount(0);
      expect(config(app)).not.toContain('[speech]');
    } finally {
      await app.close();
      await server.close();
    }
  });

  test('one text is read at a time: a second has to wait', async ({ app, ui }) => {
    test.setTimeout(90_000);
    const server = await speechServer({ delayMs: 1200 });
    try {
      const screen = await openLocalModels(app);
      await addServer(screen, server.url);
      await expect(screen.locator('#speech-model .panel.found').first()).toContainText('In use:', { timeout: 30_000 });
      await backToNotes(app);
      const both = await ui.evaluate(async () => {
        const api = (window as any).notesApi;
        const first = api.speak('First.').then(() => 'worked', (e: unknown) => String(e));
        const second = api.speak('Second.').then(() => 'worked', (e: unknown) => String(e));
        return Promise.all([first, second]);
      });
      expect(both[0]).toBe('worked');
      expect(both[1]).toContain('still being read');
    } finally {
      await server.close();
    }
  });

  test('a server that refuses is not saved, and says why', async ({ app }) => {
    const server = await speechServer({ refuse: true });
    try {
      const screen = await openLocalModels(app);
      await addServer(screen, server.url);
      await expect(screen.locator('#speech-model .status.bad')).toContainText("model 'kokoro' is not installed", { timeout: 30_000 });
      expect(config(app)).not.toContain('[speech]');
      await expect(screen.locator('#speech-model').getByText('In use:')).toHaveCount(0);
    } finally {
      await server.close();
    }
  });

  test('a server that answers with something other than a WAV file is not saved', async ({ app }) => {
    const server = await speechServer({ mp3: true });
    try {
      const screen = await openLocalModels(app);
      await addServer(screen, server.url);
      await expect(screen.locator('#speech-model .status.bad')).toContainText('not a WAV file', { timeout: 30_000 });
      expect(config(app)).not.toContain('[speech]');
    } finally {
      await server.close();
    }
  });

  test('a server that is not on this computer is refused', async ({ app }) => {
    const screen = await openLocalModels(app);
    await addServer(screen, 'https://api.openai.com');
    await expect(screen.locator('#speech-model .status.bad')).toContainText('has to be on this computer', { timeout: 30_000 });
    await expect(screen.locator('#speech-model .status.bad')).toContainText('your notes stay here');
    expect(config(app)).not.toContain('[speech]');
  });

  test('a program is given the text, makes the sound file where {output} is, and nothing is kept', async ({ app, ui }) => {
    test.setTimeout(120_000);
    const script = test.info().outputPath('speech-stand-in.js');
    const report = test.info().outputPath('report.json');
    fs.writeFileSync(
      script,
      `const fs = require('fs');
const [output, report, extra] = process.argv.slice(2);
const text = fs.readFileSync(0, 'utf8');
const rate = 16000, n = rate / 4;
const wav = Buffer.alloc(44 + n * 2);
wav.write('RIFF', 0); wav.writeUInt32LE(36 + n * 2, 4); wav.write('WAVEfmt ', 8);
wav.writeUInt32LE(16, 16); wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22);
wav.writeUInt32LE(rate, 24); wav.writeUInt32LE(rate * 2, 28); wav.writeUInt16LE(2, 32); wav.writeUInt16LE(16, 34);
wav.write('data', 36); wav.writeUInt32LE(n * 2, 40);
for (let i = 0; i < n; i++) wav.writeInt16LE(Math.round(Math.sin(i / 8) * 9000), 44 + i * 2);
fs.writeFileSync(output, wav);
fs.writeFileSync(report, JSON.stringify({ text, output, textFile: fs.readFileSync(extra, 'utf8') }));
`,
    );
    const screen = await openLocalModels(app);
    const speech = screen.locator('#speech-model');
    await speech.getByRole('button', { name: /A program/ }).click();
    await speech.locator('#speech-command-program').fill(process.execPath);
    await speech.locator('#speech-command-args').fill(`"${script}" {output} "${report}" {file}`);
    await speech.getByRole('button', { name: 'Test and use' }).click();
    await expect(speech.locator('.panel.found').first()).toContainText('In use: node', { timeout: 60_000 });
    const saved = config(app);
    expect(saved).toContain('kind = "command"');
    expect(saved).toContain('{output}');
    expect(saved).not.toMatch(/voice = /); // a program has its own voice

    await backToNotes(app);
    expect(await ui.evaluate(() => (window as any).appStatus.get().then((s: any) => s.speech))).toEqual({ label: 'node', voice: null });
    const result = await ui.evaluate(SPEAK_AND_PLAY, 'héllo wörld');
    expect(result.type).toBe('audio/wav');
    expect(result.duration).toBeCloseTo(0.25, 1);
    const seen = JSON.parse(fs.readFileSync(report, 'utf8'));
    expect(seen.text).toBe('héllo wörld'); // on its standard input
    expect(seen.textFile).toBe('héllo wörld'); // and as a file, because the arguments asked for one
    expect(path.dirname(path.dirname(seen.output))).toBe(path.join(app.home, 'voice'));
    expect(fs.existsSync(seen.output)).toBe(false);
    expect(fs.readdirSync(path.join(app.home, 'voice', 'tmp'))).toEqual([]);
    // A program has no list of voices to pick from.
    expect(await ui.evaluate(() => (window as any).notesApi.speechVoices())).toEqual([]);
  });

  test('Kokoro is looked for on this computer, and what to run to set it up is shown', async ({ app }) => {
    test.setTimeout(120_000);
    const screen = await openLocalModels(app);
    const found = await setupCall<{ python_found: boolean; python: string | null; install_command: string | null }>(app, 'speech_detect');
    const kokoro = screen.locator('#speech-model .panel.found').filter({ hasText: 'Kokoro' });
    if (found.python) {
      // A computer that has it (here, a Python on the PATH with kokoro-onnx): the model and the voices are offered.
      await expect(kokoro.locator('#kokoro-model')).toBeVisible({ timeout: 60_000 });
      return;
    }
    if (!found.install_command) {
      await expect(kokoro).toContainText('Python', { timeout: 60_000 });
      return;
    }
    await expect(kokoro).toContainText('not set up', { timeout: 60_000 });
    // One command, which names the helper the app keeps in its own folder.
    const command = kokoro.locator('code');
    await expect(command).toContainText('kokoro_helper.py" install');
    await expect(command).toContainText(path.join(app.home, 'voice'));
    expect(fs.readFileSync(path.join(app.home, 'voice', 'kokoro_helper.py'), 'utf8')).toContain('def install(');
    expect(config(app)).not.toContain('[speech]');
  });

  // Uses the Kokoro this computer really has under the real app folder (set up by the helper's own
  // `install`), linked into the test's folder, so it is skipped where there is none.
  test('Kokoro: a voice is chosen and heard, saved, and read with by the notes page', async () => {
    test.setTimeout(300_000);
    const real = path.join(os.homedir(), '.malleable-notes', 'voice');
    const parts = ['kokoro', 'kokoro-env'].map((name) => path.join(real, name));
    test.skip(!parts.every((p) => fs.existsSync(p)) || !fs.existsSync(path.join(real, 'kokoro', 'kokoro-v1.0.onnx')), 'this computer has no Kokoro set up');
    const app = await App.launch({ browserArgs: '--autoplay-policy=no-user-gesture-required' });
    const links = parts.map((p) => path.join(app.home, 'voice', path.basename(p)));
    try {
      fs.mkdirSync(path.join(app.home, 'voice'), { recursive: true });
      parts.forEach((target, i) => fs.symlinkSync(target, links[i], 'junction'));
      const ui = app.main();
      const screen = await openLocalModels(app);
      await screen.evaluate(WATCH_PLAYING);
      const speech = screen.locator('#speech-model');
      const voices = speech.locator('#kokoro-voice');
      await expect(voices).toBeVisible({ timeout: 90_000 });
      // The voices are grouped by language, shown by person, and only those the app can read in.
      expect(await voices.locator('option').count()).toBeGreaterThan(30);
      await expect(voices.locator('optgroup')).toHaveCount(7);
      await expect(voices.locator('option[value="bm_george"]')).toHaveText('George, male');
      await expect(voices.locator('option[value="jf_alpha"]')).toHaveCount(0);
      await expect(voices).toHaveValue('af_heart');
      await expect(speech.locator('#kokoro-model option[value="kokoro-v1.0"]')).toHaveText('kokoro-v1.0 (downloaded)');

      // Choose a voice and listen to it before it is used.
      await voices.selectOption('bm_george');
      await speech.locator('#kokoro-hear').click();
      await expect(speech.locator('.status.ok')).toContainText('It works', { timeout: 120_000 });
      await expect.poll(async () => (await played(screen)).length).toBe(1);
      expect((await played(screen))[0]).toBeGreaterThan(2.5); // a sentence, not a click
      expect(config(app)).not.toContain('[speech]'); // hearing it is not choosing it

      await speech.locator('#kokoro-use').click();
      await expect(speech.locator('.panel.found').first()).toContainText('In use: Kokoro · George, male', { timeout: 120_000 });
      expect(config(app)).toMatch(/\[speech\]\s+kind = "kokoro"[\s\S]*model = "kokoro-v1\.0"[\s\S]*voice = "bm_george"/);

      await backToNotes(app);
      expect((await ui.evaluate(() => (window as any).appStatus.get())).speech).toEqual({ label: 'Kokoro', voice: 'bm_george' });
      const names: string[] = await ui.evaluate(() => (window as any).notesApi.speechVoices());
      expect(names.length).toBeGreaterThan(30);
      expect(names).toContain('af_heart');
      expect(names).not.toContain('jf_alpha');

      // What a Read aloud button does, with a real voice: real speech comes back, with sound in it.
      const heard = await ui.evaluate(async (text) => {
        const blob: Blob = await (window as any).notesApi.speak(text);
        const context = new AudioContext();
        const buffer = await context.decodeAudioData(await blob.arrayBuffer());
        let peak = 0;
        for (const v of buffer.getChannelData(0)) peak = Math.max(peak, Math.abs(v));
        await context.close();
        return { type: blob.type, seconds: buffer.duration, peak };
      }, 'Dear diary, today I wrote a note. Then I read it back to myself.');
      expect(heard.type).toBe('audio/wav');
      expect(heard.seconds).toBeGreaterThan(3);
      expect(heard.peak).toBeGreaterThan(0.1);
      // And in another of the model's voices, and a voice that is not there.
      const french = await ui.evaluate(() => (window as any).notesApi.speak('Bonjour tout le monde.', { voice: 'ff_siwis', speed: 0.9 }).then((b: Blob) => b.size));
      expect(french).toBeGreaterThan(20_000);
      expect(await ui.evaluate(() => (window as any).notesApi.speak('Hi', { voice: 'nope_voice' }).then(() => 'worked', (e: unknown) => String(e)))).toContain("'nope_voice' is not one of this model's voices");
    } finally {
      // Take the links away first: what is behind them is the user's own install and must never be touched.
      for (const link of links) {
        try {
          fs.rmdirSync(link);
        } catch {
          /* it was never made */
        }
      }
      await app.close();
    }
    for (const p of parts) expect(fs.existsSync(p), `${p} is still there`).toBe(true);
  });

  test('only the setup page can choose the voice: the notes page cannot, whatever it asks', async ({ app }) => {
    const args = { kind: 'command', command: 'calc.exe' };
    for (const op of ['speech_save', 'speech_test', 'speech_get', 'speech_remove', 'speech_detect', 'speech_voices']) {
      await expect(app.invoke('setup_call', { op, args }), op).rejects.toThrow(/only available on the setup screen/);
    }
    expect(config(app)).not.toContain('[speech]');
  });
});
