import { expectGoodLayout } from '../support/browser/layout.js';
import { waitUntilStill } from '../support/browser/org-visits.js';
import { grantPlan } from '../support/browser/roles-carried.js';
import { letIn, waitForPlan } from '../support/browser/roles-organization.js';
import { newPerson, send } from '../support/browser/roles-people.js';
import { openPigeon } from '../support/browser/roles-pigeon.js';
import { expect, test } from '../support/browser/test.js';

// What someone sees follows from their role, so nobody here is the shared customer.
test.use({ storageState: { cookies: [], origins: [] } });

test('someone let in to look is not told whom an alert mails', async ({ page }) => {
  const main = page.getByRole('main');
  const card = (heading) => main.locator('section')
    .filter({ has: page.getByRole('heading', { name: heading, exact: true }) });
  const alert = card('Alerts').getByRole('row').filter({ hasText: 'Battery low' });
  let owner;
  let member;
  let organization;
  let pigeon;

  await test.step("an alert of an organization's pigeon mails the owner", async () => {
    owner = await newPerson(page);
    organization = (await send(page, 'POST', '/orgs', 201, { name: 'Harbour Lights' })).json().id;
    // The free plan has one seat only.
    await grantPlan(organization, 'growth');
    await waitForPlan(page, organization, 'growth');
    const flock = (await send(page, 'POST', '/flocks', 201, { name: 'Pier signs' })).json().id;
    await send(page, 'POST', `/flocks/${flock}/transfer`, 200, { org_id: organization });
    const { id } = (await send(page, 'POST', '/flock/pigeons', 201, {
      flock_id: flock, name: 'Pier 4 sign', connector: { Https: { endpoint: '', token: '' } },
    })).json().pigeon;
    await send(page, 'PUT', `/pigeons/${id}/shadow`, 200,
      { target_config: { telemetry_interval: 60 } });
    await send(page, 'POST', `/pigeons/${id}/alerts`, 201, {
      name: 'Battery low',
      condition: { Threshold: { key: 'battery', comparator: 'Lt', value: 20 } },
      channel: { Email: { to: [owner.email] } },
    });
    pigeon = { address: `/flocks/${flock}/pigeons/${id}` };
  });

  await test.step('a member reads whom it mails', async () => {
    member = await letIn(page, owner, organization, 'member');
    await openPigeon(page, member, pigeon);
    await expect(alert).toBeVisible();
    await expect(main.getByText(owner.email)).toBeVisible();
  });

  await test.step('the member opens the form that changes the pigeon', async () => {
    await card('Info').getByRole('button', { name: 'Edit', exact: true }).click();
    const form = page.getByRole('dialog').filter({ hasText: 'Update Pigeon' });
    await expect(form.locator('[name=name]')).toHaveValue('Pier 4 sign');
    await waitUntilStill(page);
  });
  await expectGoodLayout(page);

  await test.step('someone let in to look finds the alert and not the address', async () => {
    const viewer = await letIn(page, owner, organization, 'viewer');
    await openPigeon(page, viewer, pigeon);
    await expect(alert).toBeVisible();
    // Of the whole document, so that a tooltip or a hidden part does not tell it either.
    expect(await page.content()).not.toContain(owner.email);
  });
  await expectGoodLayout(page);
});
