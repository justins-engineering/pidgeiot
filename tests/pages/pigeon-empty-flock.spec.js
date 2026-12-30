import { expectGoodLayout } from '../support/browser/layout.js';
import { expect, test } from '../support/browser/test.js';

// The flock every page test shares holds no pigeon. A test that needs one makes its own customer.
test('a customer opens a flock that has no pigeons yet', async ({ page }) => {
  const main = page.getByRole('main');
  const reply = (path) => page.waitForResponse((response) => {
    const { pathname, searchParams } = new URL(response.url());
    return path.test(pathname) && !searchParams.has('raw');
  });
  let replies;

  await test.step('they choose "Porch lights" among their flocks', async () => {
    await page.goto('/flocks');
    // The page also says "none yet" when these fail, so the test checks that they were answered.
    replies = Promise.all([
      reply(/^\/flocks\/[0-9a-f-]{36}\/alerts$/),
      reply(/^\/flocks\/[0-9a-f-]{36}\/telemetry\/history$/),
      reply(/^\/dashboard-state\/graphs\.v1\.flock\.[0-9a-f-]{36}$/),
    ]);
    // Awaited in a later step; without this a failure before that hides the test's own message.
    replies.catch(() => {});
    await page.getByRole('link', { name: 'Porch lights' }).click();
    await expect(page).toHaveURL(/\/flocks\/[0-9a-f-]{36}\/pigeons\/?$/);
  });

  await test.step('the page names the flock and counts no pigeons', async () => {
    await expect(main.getByRole('heading', { level: 1 })).toHaveText('Porch lights');
    await expect(main.getByText('Pigeons (0)', { exact: true })).toBeVisible();
  });

  await test.step('it asks them to register the first one', async () => {
    await expect(main.getByRole('heading', { name: 'No pigeons in this flock yet' })).toBeVisible();
    await expect(main.getByRole('button', { name: 'Register Pigeon' })).toBeEnabled();
    await expect(main.getByRole('table')).toHaveCount(0);
  });

  await test.step('every card of the flock is there', async () => {
    await expect(main.getByRole('heading', { level: 2 })).toHaveText([
      'No pigeons in this flock yet', 'Flock Telemetry', 'Alerts', 'Config', 'Danger Zone',
    ]);
  });

  await test.step('its alerts, telemetry and saved graphs were answered', async () => {
    const [alerts, telemetry, graphs] = await replies;
    expect(alerts.status(), 'alerts').toBe(200);
    expect(telemetry.status(), 'telemetry').toBe(200);
    // 404 is the answer when nothing was ever saved.
    expect(graphs.status(), 'saved graphs').toBe(404);
  });

  await test.step('the flock has no graphs, no alerts and an empty config', async () => {
    await expect(main.getByText(/^No live telemetry reported for this flock yet\./)).toBeVisible();
    await expect(main.getByText(/^No graphs yet\./)).toBeVisible();
    await expect(main.getByText(/^No alerts yet\./)).toBeVisible();
    await expect(main.getByText('Flock Config [Version: 0]')).toBeVisible();
    await expect(main.getByRole('code')).toHaveText('{}');
    await expect(main.getByText('0 of 0 pigeon(s) on version 0.')).toBeVisible();
  });

  await test.step('they may delete it, since it is empty', async () => {
    await expect(main.getByRole('button', { name: 'Delete Flock' })).toBeEnabled();
    // The button is offered for a flock with pigeons too, beside this line.
    await expect(main.getByText(/^Delete all \d+ pigeon/)).toHaveCount(0);
  });

  await expectGoodLayout(page);
});
