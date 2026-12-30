import { expectGoodLayout } from '../support/browser/layout.js';
import { expect, test } from '../support/browser/test.js';

// The page is meant for a visitor who is not signed in.
test.use({ storageState: { cookies: [], origins: [] } });

test('a visitor who is not signed in is told so and goes to sign in', async ({ page }) => {
  const main = page.getByRole('main');

  await test.step('they open the page', async () => {
    await page.goto('/unauthorized');
    await expect(main.getByRole('heading', { name: '401', exact: true })).toBeVisible();
    await expect(main.getByRole('heading', { name: 'Unauthorized', exact: true })).toBeVisible();
  });

  await expectGoodLayout(page);

  await test.step('they follow the button to the sign-in form', async () => {
    await main.getByRole('link', { name: 'Sign In' }).click();
    await expect(main.getByRole('button', { name: 'Sign in with password' })).toBeVisible();
  });
});
