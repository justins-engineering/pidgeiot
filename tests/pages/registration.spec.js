import { expectGoodLayout } from '../support/browser/layout.js';
import { mailedCode, newCustomer, openPage } from '../support/browser/signin-customer.js';
import { expect, test } from '../support/browser/test.js';

// Only a signed-out visitor sees this page.
test.use({ storageState: { cookies: [], origins: [] } });

test('a visitor signs up and is mailed a code', async ({ page }) => {
  const main = page.getByRole('main');
  const password = main.getByRole('textbox', { name: 'Password' });
  const visitor = newCustomer();

  await test.step('they open the sign-up page', async () => {
    await openPage(page, '/registration');
    await expect(main.getByRole('heading', { name: 'Sign Up' })).toBeVisible();
    await expect(main.getByLabel('E-Mail')).toBeVisible();
  });

  await expectGoodLayout(page);

  await test.step('they give their address', async () => {
    await main.getByLabel('E-Mail').fill(visitor.email);
    await main.getByRole('button', { name: 'Sign up', exact: true }).click();
  });

  await test.step('they are asked for a password, under the terms', async () => {
    await expect(password).toBeVisible();
    await expect(main.getByRole('link', { name: 'Terms of Service' })).toBeVisible();
  });

  await expectGoodLayout(page);

  await test.step('the password cannot be typed before they agree to the terms', async () => {
    await password.focus();
    await page.keyboard.type('pigeon');
    await expect(password).toHaveValue('');
  });

  await test.step('they agree to the terms and choose a password', async () => {
    await main.getByRole('checkbox', { name: /I have read and agree/ }).check();
    await password.focus();
    await page.keyboard.type('pigeon');
    await expect(password).toHaveValue('pigeon');
    await password.fill(visitor.password);
    await main.getByRole('button', { name: 'Sign up', exact: true }).click();
  });

  await test.step('they are asked for the code mailed to their address', async () => {
    await expect(main.getByRole('heading', { name: 'Account Verification' })).toBeVisible();
    await expect(main.getByLabel('Verification code')).toBeVisible();
    await expect(main.getByText(`The code is for ${visitor.email}.`)).toBeVisible();
    await mailedCode(visitor.email);
  });

  await test.step('they are not signed in before the address is proven', async () => {
    await page.goto('/dashboard');
    await expect(main.getByRole('heading', { name: 'Sign In' })).toBeVisible();
  });
});
