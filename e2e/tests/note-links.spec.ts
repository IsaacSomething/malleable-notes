import fs from 'node:fs';
import type { App } from '../support/app';
import type { ChatRequest } from '../support/mock-ollama';
import { test, expect, sendMessage } from '../support/fixtures';

// The name of a note in an answer in the AI panel is a link: clicking it opens the note in the notes view.
// The note tools hand the AI a ready-made `link` for each note, the panel draws `[Title](note:<id>)` as a
// button, and the core asks the notes page (appStatus.onOpenNote) to show the note. The mock Ollama server
// is on this computer, so it counts as a local AI and may read the notes without asking.

async function addNote(app: App, title: string, body: string): Promise<string> {
  const item = await app.invoke<{ id: string }>('items_upsert', { item: { kind: 'note', title, body, meta: {} } });
  return item.id;
}

/** The tool results in the part of the conversation that belongs to the newest user message. */
function toolResultsThisRequest(req: ChatRequest): string[] {
  const lastUser = req.messages.map((m) => m.role).lastIndexOf('user');
  return req.messages.slice(lastUser + 1).filter((m) => m.role === 'tool').map((m) => m.content);
}

test.describe('Links to notes in the AI panel', () => {
  test.use({ aiModel: 'mock-vision' });

  test('clicking the name of a note in an answer opens it, even with a search hiding it', async ({ app, ui, mock }) => {
    const spanish = await addNote(app, 'Learning Spanish', 'la sobremesa: time spent chatting after a meal');
    await addNote(app, 'Car', 'The Honda brakes squeak.');
    await app.reloadUi(); // the list is loaded when the page starts

    let linkTheModelWasGiven = '';
    mock.reply = (req) => {
      const results = toolResultsThisRequest(req);
      if (results.length === 0) return { toolCall: { name: 'data_search_notes', arguments: { query: 'spanish' } } };
      linkTheModelWasGiven = JSON.parse(results.at(-1)!).notes[0].link;
      return { text: `There is one note about it: ${linkTheModelWasGiven}.` };
    };

    // The user is looking at something else: a search that matches nothing.
    await ui.locator('.search input').fill('zzzz');
    await expect(ui.locator('.list-empty')).toBeVisible();

    const panel = await app.openPanel();
    await sendMessage(panel, 'are there any notes about spanish learning');
    const link = panel.locator('.msg.agent .md-note');
    await expect(link).toHaveText('Learning Spanish');
    expect(linkTheModelWasGiven).toBe(`[Learning Spanish](note:${spanish})`);

    await link.click();
    await expect(ui.locator('.title-input')).toHaveValue('Learning Spanish');
    await expect(ui.locator('.search input')).toHaveValue('');
    await expect(ui.locator('.note-row.active .row-title')).toHaveText('Learning Spanish');
    // The panel stays where it was, so the conversation can go on.
    expect(await app.dockWidth()).toBeGreaterThan(0);
    await expect(panel.locator('.msg.notice')).toHaveCount(0);
  });

  test('a title with brackets in it is still one link', async ({ app, ui, mock }) => {
    await addNote(app, 'Plan [draft] (v2)', 'ideas for the summer');
    await app.reloadUi();
    mock.reply = (req) => {
      const results = toolResultsThisRequest(req);
      if (results.length === 0) return { toolCall: { name: 'data_list_notes', arguments: {} } };
      return { text: `This one: ${JSON.parse(results.at(-1)!).notes[0].link}` };
    };

    const panel = await app.openPanel();
    await sendMessage(panel, 'what plans do I have');
    const link = panel.locator('.msg.agent .md-note');
    await expect(link).toHaveText('Plan [draft] (v2)');
    await expect(panel.locator('.msg.agent .md-note')).toHaveCount(1);
    await link.click();
    await expect(ui.locator('.title-input')).toHaveValue('Plan [draft] (v2)');
    await expect(ui.locator('.note-row.active')).toHaveCount(1);
  });

  test('a bare note id becomes a link, and a web link stays a word that does nothing', async ({ app, ui, mock }) => {
    const id = await addNote(app, 'Learning Spanish', 'estrenar: to use something for the first time');
    await app.reloadUi();
    mock.reply = () => ({ text: `The note id: ${id}. See [the site](https://example.com/page).` });

    const panel = await app.openPanel();
    await sendMessage(panel, 'which note?');
    const reply = panel.locator('.msg.agent').last();
    await expect(reply.locator('.md-note')).toHaveText('open note');
    await expect(reply.locator('.md-note')).toHaveCount(1);
    await expect(reply.locator('.md-link')).toHaveText('the site');
    await expect(reply.locator('button')).toHaveCount(1); // the web link is not one

    await reply.locator('.md-link').click();
    await expect(ui).toHaveURL(/ui\.localhost/);
    await expect(panel.locator('.msg.notice')).toHaveCount(0);

    await reply.locator('.md-note').click();
    await expect(ui.locator('.title-input')).toHaveValue('Learning Spanish');
  });

  test('a link to a note that is gone says so', async ({ app, mock }) => {
    mock.reply = () => ({ text: 'Look at [Old note](note:00000000-0000-7000-8000-000000000000).' });
    const panel = await app.openPanel();
    await sendMessage(panel, 'show me the old note');
    await panel.locator('.msg.agent .md-note').click();
    await expect(panel.locator('.msg.notice').last()).toContainText('isn’t there any more');
  });

  test('an interface that cannot open a note gets the note shown by the app, read-only', async ({ app, ui, mock }) => {
    const id = await addNote(app, 'Learning Spanish', 'madrugar: to get up early');
    const other = await addNote(app, 'Car', 'The Honda brakes squeak.');
    // An interface from before the app asked for notes: it never calls appStatus.onOpenNote.
    const notes = app.uiFile('features/notes/notes.js');
    const source = fs.readFileSync(notes, 'utf8');
    const without = source.replace(/^[ \t]*appStatus\.onOpenNote\([^\n]*\n/m, ''); // whatever the line endings are
    expect(without).not.toEqual(source);
    fs.writeFileSync(notes, without);
    await app.newestVersion('[manual]');
    await app.reloadUi();

    mock.reply = () => ({ text: `Here: [Learning Spanish](note:${id}) and [Car](note:${other})` });
    const panel = await app.openPanel();
    await sendMessage(panel, 'where is it');
    const links = panel.locator('.msg.agent .md-note');
    await expect(links).toHaveCount(2);

    // The note is drawn over the page by the app (a closed shadow root: the host says which one and its
    // title), nothing is said to the user about the interface, and the interface itself is left alone.
    await links.first().click();
    const dialog = ui.locator(`mn-dialog[data-name="note:${id}"]`);
    await expect(dialog).toBeVisible();
    await expect(dialog).toHaveAttribute('aria-label', 'Learning Spanish');
    await expect(panel.locator('.msg.notice')).toHaveCount(0);
    await expect(ui.locator('.title-input')).toHaveCount(0);

    // Another note takes the place of the first, one dialog at a time.
    await links.last().click();
    await expect(ui.locator(`mn-dialog[data-name="note:${other}"]`)).toBeVisible();
    await expect(ui.locator('mn-dialog')).toHaveCount(1);

    await ui.keyboard.press('Escape');
    await expect(ui.locator('mn-dialog')).toHaveCount(0);
    // The panel stays where it was.
    expect(await app.dockWidth()).toBeGreaterThan(0);
  });

  test('its Go to note button opens the note for editing, even with a search hiding it', async ({ app, ui, mock }) => {
    const id = await addNote(app, 'Learning Spanish', 'madrugar: to get up early');
    await addNote(app, 'Car', 'The Honda brakes squeak.');
    const notes = app.uiFile('features/notes/notes.js');
    fs.writeFileSync(notes, fs.readFileSync(notes, 'utf8').replace(/^[ \t]*appStatus\.onOpenNote\([^\n]*\n/m, ''));
    await app.newestVersion('[manual]');
    await app.reloadUi();
    await ui.locator('.search input').fill('zzzz');
    await expect(ui.locator('.list-empty')).toBeVisible();

    mock.reply = () => ({ text: `Here: [Learning Spanish](note:${id})` });
    const panel = await app.openPanel();
    await sendMessage(panel, 'where is it');
    const dialog = ui.locator(`mn-dialog[data-name="note:${id}"]`);

    // The button has the focus, and Tab moves on to Close (the buttons are in a closed shadow root).
    await panel.locator('.msg.agent .md-note').click();
    await expect(dialog).toBeVisible();
    await ui.keyboard.press('Tab');
    await ui.keyboard.press('Enter');
    await expect(dialog).toHaveCount(0);
    await expect(ui.locator('.title-input')).toHaveCount(0); // Close does not open the note

    await panel.locator('.msg.agent .md-note').click();
    await expect(dialog).toBeVisible();
    await ui.keyboard.press('Enter'); // Go to note
    await expect(dialog).toHaveCount(0);
    await expect(ui.locator('.title-input')).toHaveValue('Learning Spanish');
    await expect(ui.locator('.search input')).toHaveValue('');
    await expect(ui.locator('.note-row.active .row-title')).toHaveText('Learning Spanish');

    // It is the note itself, not a copy: a change is saved to it.
    await ui.locator('.body-input > div').click();
    await ui.keyboard.press('Control+End');
    await ui.keyboard.type(' Edited from the link.');
    await expect(ui.locator('.save-state')).toHaveText('Saved');
    const saved = await app.invoke<{ body: string } | null>('items_get', { id });
    expect(saved?.body).toContain('Edited from the link.');
  });
});
