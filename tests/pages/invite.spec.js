import { expectGoodLayout } from '../support/browser/layout.js';
import {
  acceptTerms, newCustomer, openPage, sendPassword, signOut, signUpAndVerify,
} from '../support/browser/signin-customer.js';
import { createPaidOrganization, inviteMember } from '../support/browser/signin-invite.js';
import { expect, test } from '../support/browser/test.js';

test.describe('with customers of their own', () => {
  // Joining changes what a customer sees everywhere, so neither side is the shared one.
  test.use({ storageState: { cookies: [], origins: [] } });

  test('someone invited to an organization joins it', async ({ page }) => {
    const main = page.getByRole('main');
    const owner = newCustomer();
    const invited = newCustomer();
    let link;

    await test.step('an owner invites them and signs out', async () => {
      await signUpAndVerify(page, owner);
      await sendPassword(page, owner);
      await acceptTerms(page);
      await createPaidOrganization(page, 'Harbour Lights');
      link = await inviteMember(page, invited.email);
      await page.getByRole('button', { name: 'Done' }).click();
      await signOut(page);
    });

    await test.step('they open the link and are asked to sign in or sign up first', async () => {
      await openPage(page, link);
      await expect(main.getByRole('heading', { name: 'Organization invitation' })).toBeVisible();
      await expect(main.getByRole('link', { name: 'Sign in' })).toBeVisible();
      await expect(main.getByRole('link', { name: 'Create account' })).toBeVisible();
    });

    await expectGoodLayout(page);

    await test.step('they make an account and sign in', async () => {
      await signUpAndVerify(page, invited);
      await sendPassword(page, invited);
      await acceptTerms(page);
      await expect(main.getByRole('heading', { name: 'Welcome to PidgeIoT' })).toBeVisible();
    });

    await test.step('they open the link again and are asked to accept', async () => {
      await openPage(page, link);
      await expect(main.getByRole('button', { name: 'Accept invitation' })).toBeVisible();
    });

    await expectGoodLayout(page);

    await test.step('they accept and are welcomed by name', async () => {
      await main.getByRole('button', { name: 'Accept invitation' }).click();
      await expect(main.getByText('Welcome to Harbour Lights.')).toBeVisible();
    });

    await expectGoodLayout(page);

    await test.step('the organization lists them beside its owner', async () => {
      await main.getByRole('link', { name: 'Open the organization' }).click();
      await expect(main.getByRole('heading', { name: 'Harbour Lights', exact: true }))
        .toBeVisible();
      const row = (email) => main.getByRole('row').filter({ hasText: email });
      await expect(row(invited.email)).toContainText('member');
      await expect(row(owner.email)).toContainText('owner');
    });
  });
});

test('a customer with a link that is not an invite is told so', async ({ page }) => {
  const main = page.getByRole('main');

  await test.step('they open a link nobody made and accept', async () => {
    await openPage(page, '/invite?token=nobody-made-this-one');
    await main.getByRole('button', { name: 'Accept invitation' }).click();
  });

  await test.step('the page says the invite is no good', async () => {
    await expect(main.getByText('invite is invalid, expired, or already used')).toBeVisible();
    await expect(main.getByText('Welcome to')).toBeHidden();
  });

  await expectGoodLayout(page);
});
