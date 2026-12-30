import { signUpAndSignIn } from '../support/browser/customer.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { openPage, waitUntilStill } from '../support/browser/org-visits.js';
import { expect, test } from '../support/browser/test.js';

// An account may own one free organization, so this customer is the test's own.
test.use({ storageState: { cookies: [], origins: [] } });

test('a customer creates their one free organization', async ({ page }) => {
  const main = page.getByRole('main');
  const form = page.getByRole('dialog').filter({ hasText: 'Create Organization' });
  const create = async (name) => {
    await main.getByRole('button', { name: 'Create Organization' }).click();
    // The business fields stay empty: a tax number could go to a service outside this machine.
    await form.getByPlaceholder('e.g. Pioneer Valley Transit Authority').fill(name);
    await form.getByRole('button', { name: 'Create', exact: true }).click();
  };

  await test.step('they open their organizations and have none', async () => {
    await signUpAndSignIn(page);
    await openPage(page, '/orgs');
    await expect(main.getByRole('heading', { name: 'Organizations (0)' })).toBeVisible();
    await expect(main.getByRole('heading', { name: 'No organizations yet' })).toBeVisible();
  });
  await expectGoodLayout(page);

  await test.step('they create one and own it', async () => {
    await create('Harbour Lights');
    await expect(form).toBeHidden();
    await expect(main.getByRole('heading', { name: 'Organizations (1)' })).toBeVisible();
    await expect(main.getByRole('link', { name: /^Harbour Lights .*Your role: owner/ }))
      .toBeVisible();
  });

  await test.step('a second one is refused with the reason', async () => {
    await create('Ferry Crew');
    await expect(form.getByText('an account may own one organization on the free tier and this ' +
      'account already has one -- upgrade that organization to add more')).toBeVisible();
    await waitUntilStill(page);
  });
  await expectGoodLayout(page);

  await test.step('they still have only the first after a reload', async () => {
    await openPage(page, '/orgs');
    await expect(main.getByRole('heading', { name: 'Organizations (1)' })).toBeVisible();
    await expect(main.getByRole('heading', { name: 'Harbour Lights', exact: true })).toBeVisible();
  });
  await expectGoodLayout(page);
});
