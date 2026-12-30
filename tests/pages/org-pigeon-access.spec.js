import { accessCard, readAs, showOnly } from '../support/browser/access-card.js';
import { createFlock, createPigeon } from '../support/browser/customer.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { waitUntilStill } from '../support/browser/org-visits.js';
import { transferFlock } from '../support/browser/organization.js';
import {
  acceptTerms, newCustomer, openPage, sendPassword, signOut, signUpAndVerify,
} from '../support/browser/signin-customer.js';
import { createPaidOrganization, inviteMember } from '../support/browser/signin-invite.js';
import { expect, test } from '../support/browser/test.js';

// Joining an organization changes what a customer sees everywhere, so neither is the shared one.
test.use({ storageState: { cookies: [], origins: [] } });

test('a member of an organization sees who holds the pigeon', async ({ page }) => {
  const main = page.getByRole('main');
  const card = accessCard(page);
  const rows = card.getByRole('row').filter({ has: page.getByRole('cell') });
  const owner = newCustomer();
  const member = newCustomer();
  let organization;
  let link;
  let pigeonAddress;
  let holder;

  const showsTheHolderAlone = async (rolesInTheOrganization) => {
    await expect(rows).toHaveCount(1);
    await expect(rows).toContainText(holder);
    const { members } = await readAs(page, `/orgs/${organization}`);
    expect(members.map(({ role }) => role).sort(), 'the roles in the organization')
      .toEqual(rolesInTheOrganization);
    // One of them registered the pigeon.
    for (const { user_id: person } of members) {
      expect(person, 'a person has an id').toMatch(/^[0-9a-f-]{36}$/);
      await expect(card).not.toContainText(person);
    }
  };
  // Of the card alone: elsewhere on this page the label of "Refresh Token" wraps.
  const keepsTheLayoutRules = async () => {
    await showOnly(card);
    // Hiding the rest starts transitions.
    await waitUntilStill(page);
    await expectGoodLayout(page);
  };

  await test.step('an owner invites someone to their organization', async () => {
    await signUpAndVerify(page, owner);
    await sendPassword(page, owner);
    await acceptTerms(page);
    await createPaidOrganization(page, 'Harbour Lights');
    [organization] = new URL(page.url()).pathname.match(/[0-9a-f-]{36}/);
    link = await inviteMember(page, member.email);
    await page.getByRole('button', { name: 'Done' }).click();
  });

  await test.step("the owner registers a pigeon in the organization's flock", async () => {
    await page.getByRole('link', { name: 'Dashboard', exact: true }).click();
    await createFlock(page, 'Pier signs');
    await transferFlock(page, 'Harbour Lights');
    const { id } = await createPigeon(page, 'Pier 4 sign');
    pigeonAddress = page.url();
    const list = await readAs(page, `/pigeons/${id}/acl`);
    holder = list.find((row) => row.entity_id === organization)?.entity_id;
    expect(holder, "the pigeon's access list names the organization").toBeDefined();
  });

  await test.step('its page shows the owner the organization, and not themselves', async () => {
    await openPage(page, pigeonAddress);
    await showsTheHolderAlone(['owner']);
  });
  await keepsTheLayoutRules();

  await test.step('the member joins and opens the same page', async () => {
    await openPage(page, '/');
    await signOut(page);
    await signUpAndVerify(page, member);
    await sendPassword(page, member);
    await acceptTerms(page);
    await expect(main.getByRole('heading', { name: 'Welcome to PidgeIoT' })).toBeVisible();
    await openPage(page, link);
    await main.getByRole('button', { name: 'Accept invitation' }).click();
    await expect(main.getByText('Welcome to Harbour Lights.')).toBeVisible();
    await openPage(page, pigeonAddress);
    await expect(main.getByRole('heading', { name: 'Pier 4 sign', exact: true })).toBeVisible();
  });

  await test.step('it shows them the organization, and neither of the two people', async () => {
    await showsTheHolderAlone(['member', 'owner']);
  });
  await keepsTheLayoutRules();
});
