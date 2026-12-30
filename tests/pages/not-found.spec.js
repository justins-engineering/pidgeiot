import { expectGoodLayout } from '../support/browser/layout.js';
import { expect, test } from '../support/browser/test.js';

test.use({ storageState: { cookies: [], origins: [] } });

test('a visitor follows a dead link and finds the way home', async ({ page }) => {
  const main = page.getByRole('main');

  await test.step('they open an address that matches no page', async () => {
    await page.goto('/no-such-page');
    await expect(main.getByRole('heading', { name: '404', exact: true })).toBeVisible();
    await expect(main.getByRole('heading', { name: 'Page not found', exact: true })).toBeVisible();
    await expect(main.getByText('no-such-page')).toBeVisible();
  });

  await expectGoodLayout(page);

  await test.step('they go to the home page', async () => {
    await main.getByRole('link', { name: 'Go Home' }).click();
    await expect(page).toHaveURL('/');
    await expect(main.getByText('Page not found')).toBeHidden();
    await expect(main.getByRole('heading', { level: 1 })).toBeVisible();
  });
});
