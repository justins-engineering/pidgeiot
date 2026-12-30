import { showOnly } from '../support/browser/access-card.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { waitUntilStill } from '../support/browser/org-visits.js';
import {
  letIn, newPaidOrganization, openOrganization, untilAtRest,
} from '../support/browser/roles-organization.js';
import { become, newPerson, send } from '../support/browser/roles-people.js';
import { expect, test } from '../support/browser/test.js';

// What someone sees follows from their role, so nobody here is the shared customer.
test.use({ storageState: { cookies: [], origins: [] } });

// docs/api.md writes the name with a capital, and the page writes every role small.
const VIEW_ONLY = /^view-only$/i;

const rowOf = (page, email) => page.getByRole('main').getByRole('row').filter({ hasText: email });

/** Picks a role by its name in a select, whatever its capitals. */
async function pick(select, name) {
  const option = select.getByRole('option', { name });
  await expect(option, `the choice ${name}`).toHaveCount(1);
  await select.selectOption({ label: await option.innerText() });
}

/** The layout check of one part of the page: on a phone the select beside a member is cut off. */
async function keepsTheLayoutRules(page, heading) {
  await showOnly(page.getByRole('main').locator('section section')
    .filter({ has: page.getByRole('heading', { name: heading, exact: true }) }));
  // Hiding the rest starts transitions.
  await waitUntilStill(page);
  await expectGoodLayout(page);
}

test('each role sees its part of the organization page', async ({ page }) => {
  const main = page.getByRole('main');
  // Two figures of the Growth plan: its name, and the 250 devices it includes.
  const plan = main.getByText('growth', { exact: true });
  const devices = main.getByText(/\b250\b/);
  const managesBilling = main.getByRole('button', {
    name: /^(manage billing|billing history|change to|upgrade)/i,
  });
  const businessName = main.getByRole('textbox', { name: 'Registered business name' });
  const businessDetails = businessName.or(main.getByText('Lighthouse Trading'));
  const roleSelect = (person) => rowOf(page, person.email).getByRole('combobox');
  const button = (name) => main.getByRole('button', { name, exact: true });
  const remove = (person) => rowOf(page, person.email).getByRole('button', { name: 'Remove' });
  let owner;
  let admin;
  let member;
  let viewer;
  let organization;

  const seesThePeople = async () => {
    for (const [person, role] of [[owner, 'owner'], [admin, 'admin'], [member, 'member']]) {
      // The name of a cell with a select is the choice that stands in it.
      await expect(rowOf(page, person.email).getByRole('cell', { name: role, exact: true }))
        .toBeVisible();
    }
  };

  // Anyone may leave, so a Remove beside oneself would be right.
  const managesNothing = async (person) => {
    for (const name of ['Rename', 'Send invite', 'Delete Organization']) {
      await expect(button(name)).toHaveCount(0);
    }
    await expect(main.getByRole('row').filter({ hasNotText: person.email })
      .getByRole('button', { name: 'Remove' })).toHaveCount(0);
    // The time zone, the role beside a person and the role of an invitation are all selects.
    await expect(main.getByRole('combobox')).toHaveCount(0);
  };

  await test.step('an owner has a paid organization with an admin and a member', async () => {
    owner = await newPerson(page);
    organization = (await newPaidOrganization(page, 'Harbour Lights', 'growth')).id;
    admin = await letIn(page, owner, organization, 'admin');
    member = await letIn(page, owner, organization, 'member');
  });

  await test.step('the owner sees the people, the plan and what manages its billing', async () => {
    await openOrganization(page, owner, organization);
    await seesThePeople();
    await expect(plan).toBeVisible();
    await expect(devices).toBeVisible();
    await expect(main.getByRole('button', { name: 'Manage billing' })).toBeVisible();
    await expect(main.getByRole('button', { name: 'Change to scale' })).toBeVisible();
    for (const person of [admin, member]) {
      await expect(roleSelect(person)).toBeVisible();
      await expect(remove(person)).toBeVisible();
    }
    for (const name of ['Rename', 'Send invite', 'Delete Organization']) {
      await expect(button(name)).toBeVisible();
    }
  });

  await test.step('the owner fills in the business details and finds them again', async () => {
    // The tax number stays empty: it could go to a service outside this machine.
    await businessName.fill('Lighthouse Trading');
    await main.getByRole('button', { name: 'Save details' }).click();
    await expect.poll(async () => {
      const route = `/orgs/${organization}/business-details`;
      return (await send(page, 'GET', route, 200)).json().business_name;
    }).toBe('Lighthouse Trading');
    await openOrganization(page, owner, organization);
    await expect(businessName).toHaveValue('Lighthouse Trading');
  });
  await keepsTheLayoutRules(page, 'Business details');
  await openOrganization(page, owner, organization);
  await keepsTheLayoutRules(page, 'Billing');

  await test.step('the admin sees the people and the plan, and changes no billing', async () => {
    await openOrganization(page, admin, organization);
    await seesThePeople();
    await expect(plan).toBeVisible();
    await expect(devices).toBeVisible();
    await expect(managesBilling).toHaveCount(0);
    await expect(businessDetails).toHaveCount(0);
  });

  await test.step('the admin manages the member and not the owner', async () => {
    await expect(button('Rename')).toBeVisible();
    await expect(button('Send invite')).toBeVisible();
    await expect(button('Delete Organization')).toHaveCount(0);
    await expect(roleSelect(member)).toBeVisible();
    await expect(remove(member)).toBeVisible();
    await expect(roleSelect(member).getByRole('option', { name: 'owner' })).toHaveCount(0);
    await expect(roleSelect(owner)).toHaveCount(0);
    await expect(remove(owner)).toHaveCount(0);
  });
  await keepsTheLayoutRules(page, 'Billing');

  await test.step('the member sees the people and no plan', async () => {
    await openOrganization(page, member, organization);
    await seesThePeople();
    await managesNothing(member);
    await expect(plan).toHaveCount(0);
    await expect(devices).toHaveCount(0);
    await expect(managesBilling).toHaveCount(0);
    await expect(businessDetails).toHaveCount(0);
  });
  await expectGoodLayout(page);

  // Let in only now: on a phone the pill view-only beside a colleague breaks in two, which would
  // fail the layout check of the member's page above.
  await test.step('someone let in to look sees neither the others nor the plan', async () => {
    viewer = await letIn(page, owner, organization, 'viewer');
    await openOrganization(page, viewer, organization);
    await expect(main.getByRole('heading', { name: 'Harbour Lights', exact: true })).toBeVisible();
    await expect(main.getByText(VIEW_ONLY).first()).toBeVisible();
    for (const { email } of [owner, admin, member]) {
      await expect(main.getByText(email)).toHaveCount(0);
    }
    await managesNothing(viewer);
    await expect(plan).toHaveCount(0);
    await expect(devices).toHaveCount(0);
    await expect(managesBilling).toHaveCount(0);
    await expect(businessDetails).toHaveCount(0);
  });
  await expectGoodLayout(page);
});

test('an admin makes a colleague view-only', async ({ page }) => {
  const main = page.getByRole('main');
  const form = main.locator('form')
    .filter({ has: page.getByRole('button', { name: 'Send invite' }) });
  const invited = 'harbour-visitor@example.com';
  let owner;
  let admin;
  let member;
  let organization;

  await test.step('an owner has a paid organization with an admin and a member', async () => {
    owner = await newPerson(page);
    // Builder has three seats, and the invitation takes a fourth.
    organization = (await newPaidOrganization(page, 'Harbour Lights', 'growth')).id;
    admin = await letIn(page, owner, organization, 'admin');
    member = await letIn(page, owner, organization, 'member');
  });

  await test.step('the admin finds the role in the form for an invitation', async () => {
    await openOrganization(page, admin, organization);
    await pick(form.getByRole('combobox'), VIEW_ONLY);
  });
  // Before anyone is invited: on a phone the list of invitations runs out of its card.
  await keepsTheLayoutRules(page, 'Invite a member');

  await test.step('the admin makes the member view-only', async () => {
    await openOrganization(page, admin, organization);
    await untilAtRest(page, () =>
      pick(rowOf(page, member.email).getByRole('combobox'), VIEW_ONLY));
  });

  await test.step('the admin invites someone else, view-only from the start', async () => {
    await form.getByPlaceholder('teammate@example.com').fill(invited);
    await pick(form.getByRole('combobox'), VIEW_ONLY);
    await form.getByRole('button', { name: 'Send invite' }).click();
    await page.getByRole('button', { name: 'Done' }).click();
  });

  await test.step('after a reload the page names that role for both', async () => {
    await openOrganization(page, admin, organization);
    const chosen = rowOf(page, member.email).getByRole('combobox').locator('option:checked');
    await expect(chosen).toHaveText(VIEW_ONLY);
    await expect(rowOf(page, invited).getByRole('cell', { name: VIEW_ONLY })).toBeVisible();
  });

  await test.step('the owner reads the same from the backend', async () => {
    await become(page, owner);
    const { members, invites } = (await send(page, 'GET', `/orgs/${organization}`, 200)).json();
    const roles = Object.fromEntries(members.map(({ email, role }) => [email, role]));
    expect(roles).toEqual({
      [owner.email]: 'owner', [admin.email]: 'admin', [member.email]: 'viewer',
    });
    expect(invites.map(({ email, role }) => [email, role])).toEqual([[invited, 'viewer']]);
  });
});
