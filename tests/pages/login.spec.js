import { expectGoodLayout } from '../support/browser/layout.js';
import {
  acceptTerms, newCustomer, newPassword, sendPassword, signUpAndVerify,
} from '../support/browser/signin-customer.js';
import { expect, test } from '../support/browser/test.js';

// Only a signed-out visitor sees this page.
test.use({ storageState: { cookies: [], origins: [] } });

test('a customer signs in and gets the page they asked for', async ({ page }) => {
  const main = page.getByRole('main');
  // The shared customer's password is not kept, so this one is the test's own.
  const customer = newCustomer();

  await test.step('they have an account and are signed out', async () => {
    await signUpAndVerify(page, customer);
  });

  await test.step('they open their organizations and are asked to sign in', async () => {
    await page.goto('/orgs');
    await expect(main.getByRole('heading', { name: 'Sign In' })).toBeVisible();
    await expect(main.getByRole('button', { name: 'Sign in with password' })).toBeVisible();
  });

  await expectGoodLayout(page);

  await test.step('a wrong password is refused', async () => {
    await sendPassword(page, { ...customer, password: newPassword() });
    await expect(main.getByText(/credentials are invalid/)).toBeVisible();
    await expect(main.getByRole('heading', { name: 'Sign In' })).toBeVisible();
  });

  await expectGoodLayout(page);

  await test.step('their own password signs them in', async () => {
    await sendPassword(page, customer);
    await acceptTerms(page);
  });

  await test.step('they are on their organizations', async () => {
    await expect(main.getByRole('heading', { name: 'Organizations (0)' })).toBeVisible();
    await expect(page.getByRole('button', { name: 'User menu' })).toBeVisible();
  });
});
