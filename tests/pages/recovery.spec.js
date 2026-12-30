import { expectGoodLayout } from '../support/browser/layout.js';
import {
  acceptTerms, mailedCode, newCustomer, newPassword, openPage, sendPassword, signOut,
  signUpAndVerify,
} from '../support/browser/signin-customer.js';
import { expect, test } from '../support/browser/test.js';

// Only a signed-out visitor sees this page.
test.use({ storageState: { cookies: [], origins: [] } });

test('a customer who forgot their password gets back in with a mailed code', async ({ page }) => {
  const main = page.getByRole('main');
  // A recovery changes the account, so it is not the shared one.
  const customer = newCustomer();
  const changed = { ...customer, password: newPassword() };
  let signUpCode;

  await test.step('they have an account and are signed out', async () => {
    await signUpAndVerify(page, customer);
    signUpCode = await mailedCode(customer.email);
  });

  await test.step('they open the recovery page from the sign-in page', async () => {
    await openPage(page, '/login');
    await main.getByRole('link', { name: 'Recover your account' }).click();
    await expect(main.getByRole('heading', { name: 'Account Recovery' })).toBeVisible();
    await expect(main.getByRole('textbox', { name: 'Email' })).toBeVisible();
  });

  await expectGoodLayout(page);

  await test.step('they ask for a code', async () => {
    await main.getByRole('textbox', { name: 'Email' }).fill(customer.email);
    await main.getByRole('button', { name: 'Continue' }).click();
    await expect(main.getByLabel('Recovery code')).toBeVisible();
  });

  await expectGoodLayout(page);

  await test.step('they enter the code from the mail', async () => {
    await main.getByLabel('Recovery code')
      .fill(await mailedCode(customer.email, [signUpCode]));
    await main.getByRole('button', { name: 'Continue' }).click();
    await acceptTerms(page);
  });

  await test.step('they are in their own settings and save a new password', async () => {
    await expect(main.getByRole('heading', { name: 'User Settings' })).toBeVisible();
    await expect(main.getByRole('textbox', { name: 'E-Mail' })).toHaveValue(customer.email);
    const password = main.locator('section')
      .filter({ has: page.getByRole('heading', { name: 'Password', exact: true }) });
    await password.getByRole('textbox', { name: 'Password' }).fill(changed.password);
    await password.getByRole('button', { name: 'Save' }).click();
    await expect(page.getByText('Your changes have been saved!')).toBeVisible();
  });

  await test.step('they sign out and the new password signs them in', async () => {
    await signOut(page);
    await openPage(page, '/login');
    await sendPassword(page, changed);
    await expect(main.getByRole('heading', { name: 'Welcome to PidgeIoT' })).toBeVisible();
  });
});
