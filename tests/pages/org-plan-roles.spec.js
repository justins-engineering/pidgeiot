import { grantPlan, keepsTheLayoutRules } from '../support/browser/roles-carried.js';
import {
  letIn, openOrganization, untilAtRest, waitForPlan,
} from '../support/browser/roles-organization.js';
import { newPerson, send } from '../support/browser/roles-people.js';
import { expect, test } from '../support/browser/test.js';

// What someone sees follows from their role, so nobody here is the shared customer.
test.use({ storageState: { cookies: [], origins: [] } });

test('an admin reads a granted plan and only the owner changes it', async ({ page }) => {
  const main = page.getByRole('main');
  const granted = main.getByText(/complimentary \(growth\)/i);
  // The devices the Growth plan includes.
  const devices = main.getByText(/\b250\b/);
  const billing = main.locator('section section')
    .filter({ has: page.getByRole('heading', { name: 'Billing', exact: true }) });
  const enabled = page.locator(':enabled, a[href]');
  const controls = (name) =>
    main.getByRole('button', { name }).or(main.getByRole('link', { name })).and(enabled);
  const checkouts = [];
  let owner;
  let admin;
  let member;
  let organization;
  let pressed;

  page.on('request', (request) => {
    const { pathname } = new URL(request.url());
    if (request.method() === 'POST' && pathname.endsWith('/billing/checkout')) {
      checkouts.push(pathname);
    }
  });

  await test.step('an organization on a granted plan has an admin and a member', async () => {
    owner = await newPerson(page);
    organization = (await send(page, 'POST', '/orgs', 201, { name: 'Harbour Lights' })).json().id;
    // The free plan has one seat only.
    await grantPlan(organization, 'growth');
    await waitForPlan(page, organization, 'growth');
    admin = await letIn(page, owner, organization, 'admin');
    member = await letIn(page, owner, organization, 'member');
  });

  await test.step('the owner sees that the plan is granted', async () => {
    await openOrganization(page, owner, organization);
    await expect(granted).toBeVisible();
    await expect(devices).toBeVisible();
  });
  await keepsTheLayoutRules(billing);

  await test.step('the owner starts a checkout for another plan', async () => {
    await openOrganization(page, owner, organization);
    const upgrade = controls(/upgrade/i).first();
    pressed = (await upgrade.innerText()).trim();
    await upgrade.click();
    await expect(page.getByRole('heading', { name: 'Stripe stub: checkout' })).toBeVisible();
    expect(checkouts).toEqual([`/orgs/${organization}/billing/checkout`]);
  });

  await test.step('the admin sees the plan and nothing that pays or changes it', async () => {
    await openOrganization(page, admin, organization);
    await expect(main.getByRole('heading', { name: 'Harbour Lights', exact: true })).toBeVisible();
    await expect(granted).toBeVisible();
    await expect(devices).toBeVisible();
    await expect(controls(/^(manage billing|billing history|change to|upgrade)/i)).toHaveCount(0);
    await expect(controls(pressed)).toHaveCount(0);
  });
  // Of this card alone: on a phone the select beside a member is cut off.
  await keepsTheLayoutRules(billing);

  await test.step('the admin may give the member any role but owner', async () => {
    await openOrganization(page, admin, organization);
    const roles = main.getByRole('row').filter({ hasText: member.email })
      .getByRole('combobox').getByRole('option');
    const names = (await roles.allInnerTexts()).map((name) => name.trim().toLowerCase());
    expect(names.sort()).toEqual(['admin', 'member', 'view-only']);
  });

  await test.step('the admin invites someone to look', async () => {
    const form = main.locator('form')
      .filter({ has: page.getByRole('button', { name: 'Send invite' }) });
    await form.getByPlaceholder('teammate@example.com').fill('harbour-visitor@example.com');
    const role = form.getByRole('combobox');
    await role.selectOption({
      label: await role.getByRole('option', { name: /^view-only$/i }).innerText(),
    });
    await untilAtRest(page, () => form.getByRole('button', { name: 'Send invite' }).click());
  });
  // Of the dialog alone: on a phone the "Revoke" button behind it lies outside its card.
  await keepsTheLayoutRules(page.locator('.modal-box').filter({ hasText: /\/invite\?token=/ }));
});
