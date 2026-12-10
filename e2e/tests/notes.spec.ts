import { test, expect } from '../support/fixtures';
import type { Page } from '@playwright/test';

/** Add notes straight through the data API, then reload so the list shows them. */
async function seed(app: import('../support/app').App, ui: Page, notes: Array<[string, string]>) {
  await ui.evaluate(async (notes) => {
    for (const [title, body] of notes) {
      await (window as any).notesApi.upsert({ kind: 'note', title, body });
      await new Promise((r) => setTimeout(r, 15)); // distinct "last edited" times
    }
  }, notes);
  await app.reloadUi();
}

test.describe('Notes', () => {
  test('opens on the default notes UI with an empty list', async ({ ui }) => {
    await expect(ui.locator('.list-empty')).toHaveText('No notes yet');
    await expect(ui.locator('.empty-state')).toContainText('Select a note');
    await expect(ui.locator('.statusbar')).toContainText('No AI connected');
    await expect(ui.locator('.statusbar')).toContainText('0 notes');
  });

  test('a new note is saved as you type and is still there after a reload', async ({ app, ui }) => {
    await ui.getByRole('button', { name: 'New note', exact: true }).click();
    await ui.locator('.title-input').fill('Shopping list');
    await ui.locator('.body-input > div').fill('milk eggs bread');
    // The list shows what was saved, so these only pass once the save went through.
    await expect(ui.locator('.note-row .row-title')).toHaveText(['Shopping list']);
    await expect(ui.locator('.note-row .row-snippet')).toContainText('milk eggs bread');
    await expect(ui.locator('.save-state')).toHaveText('Saved');
    await expect(ui.locator('.statusbar')).toContainText('3 words');
    await expect(ui.locator('.statusbar')).toContainText('1 note');

    await app.reloadUi();
    await expect(ui.locator('.note-row .row-title')).toHaveText(['Shopping list']);
    await expect(ui.locator('.body-input')).toHaveJSProperty('value', 'milk eggs bread');
  });

  test('Ctrl+N starts a new note with the title ready to type', async ({ ui }) => {
    await ui.keyboard.press('Control+n');
    await expect(ui.locator('.title-input')).toBeFocused();
    await ui.keyboard.type('Typed straight away');
    await expect(ui.locator('.note-row .row-title')).toHaveText(['Typed straight away']);
  });

  test('search narrows the list to matching notes, and Escape clears it', async ({ app, ui }) => {
    await seed(app, ui, [
      ['Apples', 'A red fruit'],
      ['Carrots', 'An orange vegetable'],
      ['Bananas', 'A yellow fruit'],
    ]);
    await expect(ui.locator('.note-row')).toHaveCount(3);
    const search = ui.getByPlaceholder('Search');
    await search.fill('fruit');
    await expect(ui.locator('.note-row')).toHaveCount(2);
    await expect(ui.locator('.note-list')).not.toContainText('Carrots');
    await search.press('Escape');
    await expect(ui.locator('.note-row')).toHaveCount(3);
    await search.fill('nothing like this');
    await expect(ui.locator('.list-empty')).toHaveText('No matching notes');
  });

  test('there is no pinning, and a note marked pinned sits where its date puts it', async ({ app, ui }) => {
    await ui.evaluate(() => (window as any).notesApi.upsert({ kind: 'note', title: 'Older note', body: 'written first', pinned: true }));
    await seed(app, ui, [['Newer note', 'written second']]);
    await expect(ui.locator('.note-row .row-title')).toHaveText(['Newer note', 'Older note']);
    await ui.locator('.note-row', { hasText: 'Older note' }).click();
    await expect(ui.locator('.toolbar-actions button')).toHaveText(['History', 'Delete']);
  });

  test('there is no archive, and a note marked archived is listed and found like any other', async ({ app, ui }) => {
    await ui.evaluate(() => (window as any).notesApi.upsert({ kind: 'note', title: 'Old idea', body: 'maybe later', archived: true }));
    await seed(app, ui, [['Shopping', 'eggs']]);
    await expect(ui.locator('.note-row .row-title')).toHaveText(['Shopping', 'Old idea']);
    await ui.getByPlaceholder('Search').fill('later maybe');
    await expect(ui.locator('.note-row .row-title')).toHaveText(['Old idea']);

    await ui.locator('.note-row').click();
    await expect(ui.getByRole('button', { name: 'Archive' })).toHaveCount(0);
  });

  test('a long note is listed by its start, opens whole, and is saved whole', async ({ app, ui }) => {
    const tail = 'the very last words';
    const long = `First line of a long note. ${'filler '.repeat(900)}${tail}`;
    await seed(app, ui, [['Long one', long]]);

    // The page holds only the start of the text, not all 6,000 characters of it.
    const held = await ui.evaluate(() => {
      const note = (window as any).Alpine.$data(document.querySelector('.notes')).notes[0];
      return { length: note.body.length, truncated: note.body_truncated };
    });
    expect(held.truncated).toBe(true);
    expect(held.length).toBe(400);
    await expect(ui.locator('.row-snippet')).toContainText('First line of a long note.');

    // Opened, it is read whole.
    await ui.locator('.note-row', { hasText: 'Long one' }).click();
    await expect(ui.locator('.body-input')).toHaveJSProperty('value', long);

    // A change to the title saves the whole text back, not the start of it.
    await ui.locator('.title-input').fill('Long one, renamed');
    await expect(ui.locator('.save-state')).toHaveText('Saved');
    const stored = await ui.evaluate(async () => {
      const [item] = await (window as any).notesApi.list();
      return { title: item.title, body: item.body };
    });
    expect(stored).toEqual({ title: 'Long one, renamed', body: long });
  });

  test('search finds a note by words far into its text, an archived one too', async ({ app, ui }) => {
    await ui.evaluate(() =>
      (window as any).notesApi.upsert({ kind: 'note', title: 'Archived long', body: `${'padding '.repeat(300)}needleword`, archived: true }),
    );
    await seed(app, ui, [['Live long', `${'padding '.repeat(300)}needleword too`]]);
    await ui.getByPlaceholder('Search').fill('needleword');
    await expect(ui.locator('.note-row .row-title')).toHaveCount(2);
    await ui.locator('.note-row', { hasText: 'Archived long' }).click();
    await expect(ui.locator('.body-input')).toContainText('needleword');
  });

  test('the data API can cut texts, and a cut item is not accepted back', async ({ ui }) => {
    const result = await ui.evaluate(async () => {
      const api = (window as any).notesApi;
      const saved = await api.upsert({ kind: 'note', title: 'api', body: '0123456789'.repeat(10) });
      const cut = (await api.list({ body_chars: 12 }))[0];
      let refusal = '';
      try {
        await api.upsert(cut);
      } catch (err: any) {
        refusal = String(err?.message || err);
      }
      const whole = await api.get(saved.id);
      const found = await api.search('api', { body_chars: 3 });
      return { cutLength: cut.body.length, flagged: cut.body_truncated, refusal, kept: whole.body.length, whole: whole.body_truncated, found: found[0].body, foundCut: found[0].body_truncated };
    });
    expect(result.cutLength).toBe(12);
    expect(result.flagged).toBe(true);
    expect(result.refusal).toContain('notesApi.get');
    expect(result.kept).toBe(100);
    expect(result.whole).toBeUndefined();
    expect(result.found).toBe('012');
    expect(result.foundCut).toBe(true);
  });

  test('deleting asks for a second click', async ({ app, ui }) => {
    await seed(app, ui, [['Temporary', 'delete me']]);
    await ui.locator('.note-row', { hasText: 'Temporary' }).click();
    const del = ui.locator('.toolbar-actions .danger');
    await del.click();
    await expect(del).toHaveText('Click again to delete');
    await expect(ui.locator('.note-row')).toHaveCount(1);
    await del.click();
    await expect(ui.locator('.list-empty')).toHaveText('No notes yet');
  });

  test('every note is listed, however many there are', async ({ app, ui }) => {
    await ui.evaluate(async () => {
      const api = (window as any).notesApi;
      await api.upsert({ kind: 'note', title: 'The very first', body: 'made before all the others' });
      await new Promise((r) => setTimeout(r, 20));
      for (let i = 0; i < 1099; i += 100) {
        const batch = Array.from({ length: Math.min(100, 1099 - i) }, (_, n) => i + n);
        await Promise.all(batch.map((n) => api.upsert({ kind: 'note', title: `Note ${n}`, body: 'x' })));
      }
    });
    await app.reloadUi();
    await expect(ui.locator('.statusbar')).toContainText('1100 notes');
    // Rows are drawn as the list is scrolled, down to the last one.
    await expect
      .poll(async () => {
        await ui.locator('#note-list').evaluate((list) => (list.scrollTop = list.scrollHeight));
        return ui.locator('.note-row').count();
      })
      .toBe(1100);
    await expect(ui.locator('.note-row .row-title').last()).toHaveText('The very first');
  });
});
