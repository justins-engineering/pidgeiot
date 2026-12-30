import { expectGoodLayout } from '../support/browser/layout.js';
import { expect, test } from '../support/browser/test.js';

test('a customer comes back from the sign-in service, signed in or signed out', async ({
  page, context,
}) => {
  const main = page.getByRole('main');
  let answer;
  const answered = new Promise((resolve) => { answer = resolve; });

  await test.step('the browser holds a new session that the dashboard has not seen', async () => {
    // The dashboard's own note of when the session ends. A sign-in form leaves none behind.
    await context.clearCookies({ name: 'session_expiry' });
  });

  await test.step('they come back signed in and wait while the session is checked', async () => {
    // The page is gone once the sign-in service answers, so the answer waits for the layout rules.
    await page.route((url) => url.pathname === '/sessions/whoami', async (route) => {
      await answered;
      await route.continue();
    });
    await page.goto('/session/local?state=true');
    await expect(main.getByText('Synchronizing secure session...')).toBeVisible();
  });

  await expectGoodLayout(page);

  await test.step('they land on their dashboard', async () => {
    answer();
    await expect(main.getByRole('heading', { name: 'Fleet Overview' })).toBeVisible();
    await expect(main.getByRole('link', { name: 'Porch lights' })).toBeVisible();
  });

  await test.step('they are still signed in on another page', async () => {
    await page.goto('/flocks');
    await expect(main.getByRole('heading', { name: 'Porch lights', exact: true })).toBeVisible();
  });

  await test.step('they come back signed out and land on the home page', async () => {
    await page.goto('/session/local?state=false');
    await expect(page).toHaveURL('/');
    await expect(page.getByRole('banner').getByRole('link', { name: 'Login' })).toBeVisible();
    await expect(page.getByRole('button', { name: 'User menu' })).toBeHidden();
  });
});
