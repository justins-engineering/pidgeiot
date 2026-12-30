import { expectGoodLayout } from '../support/browser/layout.js';
import {
  mailedCode, newCustomer, openPage, signUp,
} from '../support/browser/signin-customer.js';
import { expect, test } from '../support/browser/test.js';

// Someone whose address is not proven yet cannot be signed in.
test.use({ storageState: { cookies: [], origins: [] } });

test('a customer asks for a new code and proves their address with it', async ({ page }) => {
  const main = page.getByRole('main');
  const code = main.getByLabel('Verification code');
  // The shared customer's address is proven already.
  const customer = newCustomer();
  let firstCode;

  await test.step('they signed up and left without entering the code', async () => {
    await signUp(page, customer);
    firstCode = await mailedCode(customer.email);
  });

  await test.step('they open the verification page again', async () => {
    await openPage(page, '/verification');
    await expect(main.getByRole('heading', { name: 'Account Verification' })).toBeVisible();
    await expect(main.getByText('ask for a new code here')).toBeVisible();
  });

  await expectGoodLayout(page);

  await test.step('they ask for a new code', async () => {
    await main.getByRole('textbox', { name: 'Email' }).fill(customer.email);
    await main.getByRole('button', { name: 'Continue' }).click();
    await expect(code).toBeVisible();
    await expect(main.getByText(`The code is for ${customer.email}.`)).toBeVisible();
  });

  await expectGoodLayout(page);

  await test.step('a code nobody mailed is refused', async () => {
    const secondCode = await mailedCode(customer.email, [firstCode]);
    const wrongCode = ['000000', '111111', '222222']
      .find((guess) => guess !== firstCode && guess !== secondCode);
    await code.fill(wrongCode);
    await main.getByRole('button', { name: 'Continue' }).click();
    await expect(main.getByText(/code is invalid/)).toBeVisible();
  });

  await test.step('the code from the new mail is taken and they can sign in', async () => {
    await code.fill(await mailedCode(customer.email, [firstCode]));
    await main.getByRole('button', { name: 'Continue' }).click();
    await expect(main.getByRole('heading', { name: 'Sign In' })).toBeVisible();
  });
});
