import { expectGoodLayout } from '../support/browser/layout.js';
import {
  acceptTerms, newCustomer, newPassword, openPage, sendPassword, signOut, signUpAndVerify,
} from '../support/browser/signin-customer.js';
import { expect, test } from '../support/browser/test.js';

// The tests change the account, so it is not the shared one. That one's address is also wider than
// its box on a phone, which the layout rules report although a text box scrolls.
test.use({ storageState: { cookies: [], origins: [] } });

let customer;

test.beforeEach('a customer of the test\'s own signs in', async ({ page }) => {
  customer = newCustomer();
  await signUpAndVerify(page, customer);
  await sendPassword(page, customer);
  await acceptTerms(page);
  await expect(page.getByRole('heading', { name: 'Welcome to PidgeIoT' })).toBeVisible();
});

// Each part of the page is a form with a Save button of its own.
function part(page, name) {
  return page.getByRole('main').locator('section')
    .filter({ has: page.getByRole('heading', { name, exact: true }) });
}

test('a customer adds their name to their account', async ({ page }) => {
  const profile = part(page, 'Profile');

  await test.step('they open their settings and see their address', async () => {
    await openPage(page, '/settings');
    await expect(page.getByRole('heading', { name: 'User Settings' })).toBeVisible();
    await expect(profile.getByRole('textbox', { name: 'E-Mail' })).toHaveValue(customer.email);
  });

  await expectGoodLayout(page);

  await test.step('they save their name', async () => {
    await profile.getByRole('textbox', { name: 'First Name' }).fill('Ada');
    await profile.getByRole('textbox', { name: 'Last Name' }).fill('Okafor');
    await profile.getByRole('button', { name: 'Save' }).click();
    await expect(page.getByText('Your changes have been saved!')).toBeVisible();
  });

  await expectGoodLayout(page);

  await test.step('the name is there when they come back', async () => {
    await openPage(page, '/settings');
    await expect(profile.getByRole('textbox', { name: 'First Name' })).toHaveValue('Ada');
    await expect(profile.getByRole('textbox', { name: 'Last Name' })).toHaveValue('Okafor');
    await expect(profile.getByRole('textbox', { name: 'E-Mail' })).toHaveValue(customer.email);
  });
});

test('a customer changes their password', async ({ page }) => {
  const main = page.getByRole('main');
  const changed = { ...customer, password: newPassword() };

  await test.step('they save a new password in their settings', async () => {
    await openPage(page, '/settings');
    const password = part(page, 'Password');
    await password.getByRole('textbox', { name: 'Password' }).fill(changed.password);
    await password.getByRole('button', { name: 'Save' }).click();
    await expect(page.getByText('Your changes have been saved!')).toBeVisible();
  });

  await expectGoodLayout(page);

  await test.step('they sign out', async () => {
    await signOut(page);
  });

  await test.step('the old password is refused', async () => {
    await openPage(page, '/login');
    await sendPassword(page, customer);
    await expect(main.getByText(/credentials are invalid/)).toBeVisible();
  });

  await test.step('the new password signs them in', async () => {
    await sendPassword(page, changed);
    await expect(main.getByRole('heading', { name: 'Welcome to PidgeIoT' })).toBeVisible();
  });
});
