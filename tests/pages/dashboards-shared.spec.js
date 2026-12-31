import { readAs } from '../support/browser/access-card.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { waitUntilStill } from '../support/browser/org-visits.js';
import { grantPlan } from '../support/browser/roles-carried.js';
import { letIn, untilAtRest, waitForPlan } from '../support/browser/roles-organization.js';
import { become, newPerson, send } from '../support/browser/roles-people.js';
import { openPage } from '../support/browser/signin-customer.js';
import { expect, test } from '../support/browser/test.js';

// What someone finds follows from their role, so nobody here is the shared customer.
test.use({ storageState: { cookies: [], origins: [] } });

test('everyone in an organization finds its dashboard, and someone let in to look keeps one of ' +
  'their own', async ({ page }) => {
  const main = page.getByRole('main');
  const button = (name) => main.getByRole('button', { name, exact: true });
  const shared = main.getByRole('link', { name: /Pier office/ });
  const holder = main.getByRole('combobox', { name: 'Belongs to' });
  const openDashboards = async (person) => {
    await become(page, person);
    await untilAtRest(page, () => openPage(page, '/dashboards'));
  };
  let owner;
  let organization;

  await test.step('an owner shares a dashboard with their organization', async () => {
    owner = await newPerson(page);
    organization = (await send(page, 'POST', '/orgs', 201, { name: 'Harbour Lights' })).json().id;
    // The free plan has one seat only.
    await grantPlan(organization, 'growth');
    await waitForPlan(page, organization, 'growth');
    await send(page, 'POST', '/dashboards', 201, { name: 'Pier office', org_id: organization });
  });

  await test.step('a member finds it among their dashboards', async () => {
    const member = await letIn(page, owner, organization, 'member');
    await openDashboards(member);
    await expect(shared).toBeVisible();
  });

  await test.step('the member may make one for the organization', async () => {
    await button('New dashboard').click();
    await expect(holder.getByRole('option', { name: /Harbour Lights/ })).toHaveCount(1);
    await waitUntilStill(page);
  });
  await expectGoodLayout(page);

  await test.step('someone let in to look finds the shared one too', async () => {
    const viewer = await letIn(page, owner, organization, 'viewer');
    await openDashboards(viewer);
    await expect(shared).toBeVisible();
  });

  await test.step('they make a dashboard with the choice the form offers them', async () => {
    await button('New dashboard').click();
    await main.getByRole('textbox', { name: 'Name' }).fill('Boat shed');
    await untilAtRest(page, () => button('Create').click());
    await expect(main.getByRole('heading', { name: 'Boat shed', exact: true })).toBeVisible();
    // The list has a heading of that name too, so the address says that it opened.
    const made = (await readAs(page, '/dashboards')).find(({ name }) => name === 'Boat shed');
    await expect(page).toHaveURL(`/dashboards/${made?.id}`);
  });

  await test.step('it is theirs, beside the one of the organization', async () => {
    const listed = (await readAs(page, '/dashboards'))
      .map(({ name, org_id: held }) => [name, held ?? null]);
    expect(listed.sort()).toEqual([['Boat shed', null], ['Pier office', organization]]);
  });
});
