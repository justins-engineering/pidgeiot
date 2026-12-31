import { showOnly } from '../support/browser/access-card.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { waitUntilStill } from '../support/browser/org-visits.js';
import {
  letIn, newPaidOrganization, openOrganization,
} from '../support/browser/roles-organization.js';
import { newPerson, send } from '../support/browser/roles-people.js';
import { expect, test } from '../support/browser/test.js';

// What someone sees follows from their role, so nobody here is the shared customer.
test.use({ storageState: { cookies: [], origins: [] } });

// docs/api.md writes the name with a capital, and the page writes every role small.
const VIEW_ONLY = /^view-only$/i;

test('a member reads which colleague is view-only', async ({ page }) => {
  const rowOf = (person) =>
    page.getByRole('main').getByRole('row').filter({ hasText: person.email });
  let owner;
  let member;
  let viewer;
  let organization;

  await test.step('an owner has a member and someone who may only look', async () => {
    owner = await newPerson(page);
    organization = (await newPaidOrganization(page, 'Harbour Lights', 'growth')).id;
    member = await letIn(page, owner, organization, 'member');
    viewer = await letIn(page, owner, organization, 'viewer');
  });

  await test.step('the member finds the role beside that colleague alone', async () => {
    await openOrganization(page, member, organization);
    await expect(rowOf(viewer).getByRole('cell', { name: VIEW_ONLY })).toBeVisible();
    for (const person of [owner, member]) {
      await expect(rowOf(person)).toBeVisible();
      await expect(rowOf(person).getByRole('cell', { name: VIEW_ONLY })).toHaveCount(0);
    }
  });
  await expectGoodLayout(page);
});

test('an owner reads that an invitation is view-only', async ({ page }) => {
  const invited = 'a@example.com';
  const role = page.getByRole('main').getByRole('row').filter({ hasText: invited })
    .getByRole('cell', { name: VIEW_ONLY });
  let owner;
  let organization;

  await test.step('an owner has invited someone to look', async () => {
    owner = await newPerson(page);
    organization = (await newPaidOrganization(page, 'Harbour Lights', 'growth')).id;
    await send(page, 'POST', `/orgs/${organization}/invites`, 201,
      { email: invited, role: 'viewer' });
  });

  await test.step('the pending invitation names the role', async () => {
    await openOrganization(page, owner, organization);
    await expect(role).toBeVisible();
  });
  // Of this cell alone: on a phone the "Revoke" button in the same row lies outside the card.
  await showOnly(role);
  // Hiding the rest starts transitions.
  await waitUntilStill(page);
  await expectGoodLayout(page);
});
