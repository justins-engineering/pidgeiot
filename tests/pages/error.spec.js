import { expectGoodLayout } from '../support/browser/layout.js';
import { expect, test } from '../support/browser/test.js';

// Signing in is what fails here.
test.use({ storageState: { cookies: [], origins: [] } });

test('a visitor whose sign-in link is refused reads why', async ({ page }) => {
  const main = page.getByRole('main');

  await test.step('their link would send them to another site after the sign-in', async () => {
    await page.goto(`${process.env.TEST_KRATOS_URL}/self-service/login/browser` +
      '?return_to=https://example.com/');
    await expect(page).toHaveURL(/\/error\/?\?id=/);
    await expect(main.getByRole('heading', { name: "We've encountered an error" })).toBeVisible();
  });

  await test.step('the page names the address that was refused', async () => {
    await expect(main.getByText(/https:\/\/example\.com\/.* is not allowed/)).toBeVisible();
  });

  await expectGoodLayout(page);

  await test.step('they go to the home page', async () => {
    await main.getByRole('link', { name: 'Go Home' }).click();
    await expect(page).toHaveURL('/');
  });
});
