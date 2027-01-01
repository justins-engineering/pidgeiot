import { expectGoodLayout } from '../support/browser/layout.js';
import { grantPlan, spendMonth } from '../support/browser/roles-carried.js';
import {
  letIn, openOrganization, untilAtRest, waitForPlan,
} from '../support/browser/roles-organization.js';
import { become, newPerson, send } from '../support/browser/roles-people.js';
import { openPage } from '../support/browser/signin-customer.js';
import { expect, test } from '../support/browser/test.js';

// What someone sees follows from their role, so nobody here is the shared customer.
test.use({ storageState: { cookies: [], origins: [] } });

const PAUSED = /\bpaused\b/i;

// docs/api.md: the messages of a month on the Growth plan.
const GROWTH_MESSAGES = 7_500_000;

test('a member and someone let in to look learn that the organization is paused', async ({
  page,
}) => {
  const main = page.getByRole('main');
  const flock = main.getByRole('link').getByText('Pier signs', { exact: true });
  let owner;
  let member;
  let organization;

  await test.step('an organization on a granted plan has a flock', async () => {
    owner = await newPerson(page);
    organization = (await send(page, 'POST', '/orgs', 201, { name: 'Harbour Lights' })).json().id;
    // The free plan has one seat only.
    await grantPlan(organization, 'growth');
    await waitForPlan(page, organization, 'growth');
    const { id } = (await send(page, 'POST', '/flocks', 201, { name: 'Pier signs' })).json();
    await send(page, 'POST', `/flocks/${id}/transfer`, 200, { org_id: organization });
  });

  await test.step("the owner finds the flock on the organization's page", async () => {
    await openOrganization(page, owner, organization);
    await expect(flock).toBeVisible();
  });

  await test.step('a member reads of no pause while there are messages left', async () => {
    member = await letIn(page, owner, organization, 'member');
    await openOrganization(page, member, organization);
    await expect(flock).toBeVisible();
    await expect(main).not.toContainText(PAUSED);
  });

  await test.step('the organization spends the messages of its month', async () => {
    await spendMonth(organization, GROWTH_MESSAGES);
    await become(page, owner);
    const billing = (await send(page, 'GET', `/orgs/${organization}/billing`, 200)).json();
    expect(billing.billable_messages).toBe(GROWTH_MESSAGES);
  });

  await test.step('the member reads that it is paused', async () => {
    await openOrganization(page, member, organization);
    await expect(main.getByText(PAUSED).first()).toBeVisible();
  });
  await expectGoodLayout(page);

  await test.step('someone let in to look finds it in their list, view-only', async () => {
    await letIn(page, owner, organization, 'viewer');
    await untilAtRest(page, () => openPage(page, '/orgs'));
    await expect(main.getByRole('link', { name: /Harbour Lights/ })).toContainText(/view-only/i);
  });
  await expectGoodLayout(page);

  await test.step('they find the flock and read that the organization is paused', async () => {
    await untilAtRest(page, () => openPage(page, `/orgs/${organization}`));
    await expect(flock).toBeVisible();
    await expect(main.getByText(PAUSED).first()).toBeVisible();
  });
  await expectGoodLayout(page);
});
