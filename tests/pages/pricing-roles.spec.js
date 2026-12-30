import { expectGoodLayout } from '../support/browser/layout.js';
import {
  endSubscription, letIn, newPaidOrganization, untilAtRest,
} from '../support/browser/roles-organization.js';
import { become, newPerson } from '../support/browser/roles-people.js';
import { openPage } from '../support/browser/signin-customer.js';
import { expect, test } from '../support/browser/test.js';

// Both people's organizations decide what the page offers, so neither is the shared customer.
test.use({ storageState: { cookies: [], origins: [] } });

test('an admin is offered no checkout for an organization they do not own', async ({ page }) => {
  const upgrades = page.getByRole('main').getByRole('button', { name: /upgrade/i });
  const checkouts = [];
  let owner;
  let admin;
  let organization;

  page.on('request', (request) => {
    const { pathname } = new URL(request.url());
    if (request.method() === 'POST' && pathname.endsWith('/billing/checkout')) {
      checkouts.push(pathname);
    }
  });
  const openPricing = () => untilAtRest(page, () => openPage(page, '/pricing/'));

  await test.step('an organization with an admin has no plan any more', async () => {
    // Only a paid organization has a seat for the admin, and only one without a plan has a
    // checkout to offer.
    owner = await newPerson(page);
    const paid = await newPaidOrganization(page, 'Harbour Lights', 'builder');
    organization = paid.id;
    admin = await letIn(page, owner, organization, 'admin');
    await become(page, owner);
    await endSubscription(page, paid, 'builder');
    checkouts.length = 0;
  });

  await test.step('no upgrade the admin can press starts a checkout for it', async () => {
    await become(page, admin);
    await openPricing();
    const offered = await upgrades.count();
    for (let at = 0; at < offered; at += 1) {
      await openPricing();
      await untilAtRest(page, () => upgrades.nth(at).click());
      expect(checkouts, `the checkouts after upgrade ${at + 1}`).toEqual([]);
    }
  });
  await openPricing();
  await expectGoodLayout(page);

  await test.step('its owner is offered one', async () => {
    await become(page, owner);
    await openPricing();
    await upgrades.first().click();
    await expect(page.getByRole('heading', { name: 'Stripe stub: checkout' })).toBeVisible();
    expect(checkouts).toEqual([`/orgs/${organization}/billing/checkout`]);
  });
});
