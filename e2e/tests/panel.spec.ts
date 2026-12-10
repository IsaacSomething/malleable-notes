import type { Page } from '@playwright/test';
import fs from 'node:fs';
import { test, expect, addFiles } from '../support/fixtures';

/** Show `text` the way the panel shows a reply, in a box of its own at the end of the conversation. */
async function showMarkdown(panel: Page, text: string) {
  await panel.evaluate((text) => {
    document.getElementById('md-test')?.remove();
    const box = document.createElement('div');
    box.id = 'md-test';
    box.className = 'msg agent md';
    box.append((window as any).Markdown.render(text));
    document.getElementById('log')!.append(box);
  }, text);
  return panel.locator('#md-test');
}

test.describe('AI panel, with no AI connected', () => {
  test('Ctrl+K opens the docked panel, which offers to connect an AI', async ({ app }) => {
    const panel = await app.openPanel();
    await expect(panel.locator('.setup-card')).toContainText('Connect an AI to get started');
    await expect(panel.locator('#status')).toHaveText('No AI connected');
    await expect(panel.locator('#model-btn')).toBeHidden();
    // The notes page makes room for it.
    expect(await app.dockWidth()).toBeGreaterThanOrEqual(280);
  });

  test('the text box grows with what is typed and shows a scroll bar only when it has stopped growing', async ({ app }) => {
    const panel = await app.openPanel();
    const input = panel.locator('#input');
    /** Its height, whether it has to scroll, and whether a scroll bar is allowed to show. */
    const shape = () =>
      input.evaluate((el: HTMLTextAreaElement) => ({
        height: el.offsetHeight,
        scrolls: el.scrollHeight > el.clientHeight,
        overflowY: getComputedStyle(el).overflowY,
      }));

    // Empty, one line, and two lines (the second typed, or the first wrapping): never a scroll bar.
    const empty = await shape();
    expect(empty.scrolls).toBe(false);
    const wrapping = 'a line long enough that it wraps onto a second line in a narrow panel, but not a third';
    for (const text of ['one line', 'one line\nand a second', wrapping]) {
      await input.fill(text);
      expect(await shape(), JSON.stringify(text)).toMatchObject({ scrolls: false });
      expect((await shape()).overflowY).not.toBe('scroll');
    }

    // More lines make it taller...
    await input.fill('1\n2\n3\n4');
    const four = await shape();
    expect(four.height).toBeGreaterThan(empty.height);
    expect(four.scrolls).toBe(false);

    // ...up to a limit, after which it scrolls instead.
    await input.fill(Array.from({ length: 40 }, (_, i) => String(i)).join('\n'));
    const many = await shape();
    expect(many.height).toBeLessThanOrEqual(200);
    expect(many.scrolls).toBe(true);
    expect(many.overflowY).toBe('auto');

    // And back to nothing once it is sent or cleared.
    await input.fill('');
    expect(await shape()).toMatchObject({ height: empty.height, scrolls: false });
  });

  test('the conversation keeps its end in view while the AI works, unless the user scrolled up', async ({ app }) => {
    const panel = await app.openPanel();
    const frames = () => panel.evaluate(() => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))));
    /** How far the end of the conversation is below what can be seen. */
    const gap = () =>
      panel.evaluate(() => {
        const l = document.getElementById('log')!;
        return Math.round(l.scrollHeight - l.scrollTop - l.clientHeight);
      });
    // `append`, `el` and `startWorking` are the panel's own functions (a classic script, so they are global).
    const addRows = (n: number, tag: string) =>
      panel.evaluate(
        ([n, tag]) => {
          for (let i = 0; i < n; i++) (window as any).append((window as any).el('div', 'tool completed', `${tag} ${i}`));
        },
        [n, tag] as const,
      );
    const atEnd = async (what: string) => {
      await frames();
      expect(await gap(), what).toBeLessThan(2);
    };

    await panel.evaluate(() => (window as any).startWorking());
    await addRows(30, 'a');
    await atEnd('rows added while working');

    // A line gets taller without being an addition (a reply formatted again, a thought growing): this
    // used to leave a gap that new lines, and the working indicator, never caught up with.
    await panel.evaluate(() => {
      const w = window as any;
      const box = w.el('div', 'msg');
      box.id = 'grow';
      w.append(box);
      box.style.height = '10px';
    });
    await frames();
    await panel.evaluate(() => (document.getElementById('grow')!.style.height = '400px'));
    await atEnd('a line that grew by itself');
    await addRows(1, 'b');
    await atEnd('a row added after that');

    // The text box grows (and shrinks) under the conversation, and the panel is made narrower.
    const input = panel.locator('#input');
    await input.fill(Array.from({ length: 40 }, (_, i) => String(i)).join('\n'));
    await atEnd('the text box grew');
    await input.fill('');
    await atEnd('the text box shrank again');
    await panel.evaluate(() => (window as any).append((window as any).el('div', 'msg agent', 'word '.repeat(200))));
    await frames();
    await panel.setViewportSize({ width: 280, height: 640 });
    await atEnd('the panel was narrowed');

    // A reader who scrolled up is left where they are...
    await panel.evaluate(() => (document.getElementById('log')!.scrollTop = 0));
    await frames();
    await addRows(3, 'c');
    await frames();
    expect(await gap(), 'a reader scrolled up').toBeGreaterThan(100);

    // ...and back at the end, the conversation follows again.
    await panel.evaluate(() => {
      const l = document.getElementById('log')!;
      l.scrollTop = l.scrollHeight;
    });
    await frames();
    await addRows(2, 'd');
    await atEnd('back at the end');
    await panel.evaluate(() => (window as any).stopWorking());
  });

  test('the status bar AI item opens the panel, and closes it again', async ({ app, ui }) => {
    await ui.locator('.sb-ai').click();
    await app.panel();
    await app.panelSettled(true);
    await ui.locator('.sb-ai').click();
    await app.panelSettled(false);
  });

  test('Ctrl+K inside the panel closes it', async ({ app }) => {
    const panel = await app.openPanel();
    await panel.locator('#input').press('Control+k');
    await app.panelSettled(false);
  });

  test('pasted and dropped pictures wait as thumbnails, and a click removes one', async ({ app }) => {
    const panel = await app.openPanel();
    await addFiles(panel, 'paste', [{ name: 'clip.png', type: 'image/png' }]);
    await addFiles(panel, 'drop', [{ name: 'shot.png', type: 'image/png' }]);
    await expect(panel.locator('.thumb')).toHaveCount(2);

    await panel.locator('.thumb').first().click();
    await expect(panel.locator('.thumb')).toHaveCount(1);

    await addFiles(panel, 'drop', [{ name: 'notes.txt', type: 'text/plain' }]);
    await expect(panel.locator('.msg.notice').last()).toContainText('Only pictures can be added');
    await expect(panel.locator('.thumb')).toHaveCount(1);
  });

  test('a message carries at most five pictures', async ({ app }) => {
    const panel = await app.openPanel();
    const six = Array.from({ length: 6 }, (_, i) => ({ name: `shot-${i}.png`, type: 'image/png' }));
    await addFiles(panel, 'drop', six);
    await expect(panel.locator('.msg.notice').last()).toContainText('up to 5 images');
    await expect(panel.locator('.thumb')).toHaveCount(5);
  });

  test('a restyle reaches the panel, but not its cards, and never makes it unreadable', async ({ app }) => {
    await app.menu('ui.theme:light');
    const panel = await app.openPanel();
    const body = panel.locator('body');
    const card = panel.locator('.setup-card');
    await expect(body).toHaveCSS('background-color', 'rgb(255, 255, 255)');

    const theme = app.uiFile('core/theme.css');
    const original = fs.readFileSync(theme, 'utf8');
    const restyle = (tokens: string) => fs.writeFileSync(theme, `${original}\n:root[data-appearance] { ${tokens} }\n`);

    // Written the long way round, to show that any way of writing a colour is understood.
    restyle('--bg-primary: light-dark(rgb(10 17 40), #000); --text-primary: hsl(220 60% 96%); --accent: #e30b43; --accent-contrast: #fff; --font-sans: Georgia;');
    await expect(body).toHaveCSS('background-color', 'rgb(10, 17, 40)');
    await expect(panel.locator('#send')).toHaveCSS('background-color', 'rgb(227, 11, 67)');
    await expect(body).toHaveCSS('font-family', /^Georgia/);
    await expect(card).toHaveCSS('background-color', 'rgb(255, 255, 255)');
    await expect(card).toHaveCSS('color', 'rgb(27, 27, 29)');
    await expect(card).not.toHaveCSS('font-family', /Georgia/);

    // Text the colour of the background: the panel keeps its own look.
    restyle('--bg-primary: #0a1128; --text-primary: #0a1128;');
    await expect(body).toHaveCSS('background-color', 'rgb(255, 255, 255)');
    await expect(body).toHaveCSS('color', 'rgb(27, 27, 29)');
  });

  test('replies are formatted from Markdown', async ({ app }) => {
    const panel = await app.openPanel();
    const box = await showMarkdown(
      panel,
      [
        '# Plan',
        '',
        'Some **bold**, *italic* and `code` text.',
        '',
        '- first',
        '- second',
        '  - nested',
        '',
        '1. one',
        '2. two',
        '',
        '```js',
        'const x = 1;',
        '```',
        '',
        '> a quote',
        '',
        '| Name | Size |',
        '| --- | ---: |',
        '| a | 1 |',
        '| b | 2 |',
        '',
        'snake_case_name and 2 * 3 stay as written.',
      ].join('\n'),
    );
    await expect(box.locator('h1')).toHaveText('Plan');
    await expect(box.locator('strong')).toHaveText('bold');
    await expect(box.locator('em')).toHaveText('italic');
    await expect(box.locator('p code')).toHaveText('code');
    await expect(box.locator('ul ul > li')).toHaveText(['nested']);
    await expect(box.locator('ol > li')).toHaveText(['one', 'two']);
    await expect(box.locator('pre code')).toHaveText('const x = 1;');
    await expect(box.locator('blockquote')).toHaveText('a quote');
    await expect(box.locator('td')).toHaveText(['a', '1', 'b', '2']);
    await expect(box.locator('th').nth(1)).toHaveCSS('text-align', 'right');
    await expect(box.locator('p').last()).toHaveText('snake_case_name and 2 * 3 stay as written.');
    await expect(box.locator('p').last().locator('em, strong')).toHaveCount(0);
  });

  test('Markdown in a reply never becomes HTML or a link that navigates', async ({ app }) => {
    const panel = await app.openPanel();
    const box = await showMarkdown(
      panel,
      '<img src=x onerror="window.pwned=1"> <script>window.pwned=2</script>\n\n[click me](javascript:window.pwned=3) ![a picture](http://example.com/a.png)',
    );
    await expect(box.locator('img, script, a, iframe')).toHaveCount(0);
    await expect(box).toContainText('<img src=x');
    await expect(box.locator('.md-link')).toHaveAttribute('title', 'javascript:window.pwned=3');
    await expect(box.locator('.md-image')).toHaveText('Image: a picture');
    await box.locator('.md-link').click();
    expect(await panel.evaluate(() => (window as any).pwned)).toBeUndefined();
    await expect(panel).toHaveURL(/command-bar\.html/);
  });
});
