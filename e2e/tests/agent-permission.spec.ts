import { test, expect, sendMessage } from '../support/fixtures';

// A command-line AI asks before using a tool. The app answers for its own tools and leaves the rest
// to the user (FIXES.md #14). The stand-in agent (support/mock-agent.js) asks the way claude-agent-acp
// does and says which answer it got.

test.describe('A command-line AI asking to use a tool', () => {
  test.use({ cliAgent: 'asker' });

  test("one of the app's own is allowed once without asking; a lookalike is put to the user", async ({ app }) => {
    const panel = await app.openPanel();
    await expect(panel.locator('#status')).toContainText('ready');
    const card = panel.locator('.permission');

    await sendMessage(panel, 'Use an app tool');
    // "once", never "always", although "always" was offered first.
    // And the app had switched the agent from deciding for itself to asking (FIXES.md #19).
    await expect(panel.locator('.msg.agent').last()).toContainText('answered: once, in default mode');
    await expect(card).toHaveCount(0);
    await expect(panel.locator('#status')).toContainText('ready');

    await sendMessage(panel, 'Use a lookalike tool');
    await expect(card).toContainText('Allow');
    await card.getByRole('button', { name: 'No' }).click();
    await expect(panel.locator('.msg.agent').last()).toContainText('answered: no');
  });
});
