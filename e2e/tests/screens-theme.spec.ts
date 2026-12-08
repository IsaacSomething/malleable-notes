import fs from 'node:fs';
import { test, expect } from '../support/fixtures';

// The app's own screens take the interface's colours and font, as the AI panel does
// (panel_theme.rs). What asks the user to agree to something keeps the app's own look.

test('a restyle reaches the app screens, but not what asks to be agreed to', async ({ app, ui }) => {
  await app.menu('ui.theme:light');
  const theme = app.uiFile('core/theme.css');
  const tokens = '--bg-primary: #0a1128; --text-primary: #f1f4fc; --accent: #e30b43; --accent-contrast: #fff; --font-sans: Georgia;';
  fs.writeFileSync(theme, `${fs.readFileSync(theme, 'utf8')}\n:root[data-appearance] { ${tokens} }\n`);
  // The panel having it shows that the core does.
  const panel = await app.openPanel();
  await expect(panel.locator('body')).toHaveCSS('background-color', 'rgb(10, 17, 40)');

  const body = ui.locator('body');
  await app.menu('help.ideas');
  await expect(ui.locator('h1')).toBeVisible();
  await expect(body).toHaveCSS('background-color', 'rgb(10, 17, 40)');
  await expect(body).toHaveCSS('font-family', /^Georgia/);
  await expect(ui.locator('.btn.primary')).toHaveCSS('background-color', 'rgb(227, 11, 67)');

  // From one screen to another the theme stays, and the confirmation stands out from it.
  await app.menu('ui.reset');
  await expect(ui.locator('h1')).toHaveText('Reset to the default interface');
  await expect(body).toHaveCSS('background-color', 'rgb(10, 17, 40)');
  const ask = ui.locator('.ask');
  await expect(ask).toHaveCSS('background-color', 'rgb(255, 255, 255)');
  await expect(ask).toHaveCSS('color', 'rgb(27, 27, 29)');
  await expect(ask).not.toHaveCSS('font-family', /Georgia/);
  const button = ui.locator('.actions .btn.erase');
  await expect(button).toHaveCSS('background-color', 'rgb(196, 48, 43)');
  await expect(button).not.toHaveCSS('font-family', /Georgia/);

  // A base look picked on a screen is what that screen shows.
  await app.menu('ui.theme:dark');
  await expect(body).toHaveCSS('background-color', 'rgb(43, 43, 43)');
  await expect(body).not.toHaveCSS('font-family', /Georgia/);
});

test('with the default interface, Reading keeps its serif on the screens', async ({ app, ui }) => {
  await app.menu('ui.theme:reading');
  const panel = await app.openPanel();
  await expect(panel.locator('body')).toHaveCSS('background-color', 'rgb(245, 240, 230)');

  await app.menu('help.ideas');
  await expect(ui.locator('h1')).toBeVisible();
  await expect(ui.locator('body')).toHaveCSS('background-color', 'rgb(245, 240, 230)');
  await expect(ui.locator('body')).toHaveCSS('font-family', /Palatino/);
});
