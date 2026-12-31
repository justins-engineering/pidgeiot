import { entriesWith, keepsTheLayoutRules } from '../support/browser/activity.js';
import { createFlock, createPigeon } from '../support/browser/customer.js';
import { copiedEndpoint, device } from '../support/browser/device.js';
import { mailedInvitation, statusFor } from '../support/browser/maker-visits.js';
import { transferFlock } from '../support/browser/organization.js';
import { untilAtRest } from '../support/browser/roles-organization.js';
import {
  acceptTerms, newCustomer, openPage, sendPassword, signOut, signUpAndVerify,
} from '../support/browser/signin-customer.js';
import { createPaidOrganization } from '../support/browser/signin-invite.js';
import { expect, test } from '../support/browser/test.js';

test('an owner reads what a colleague did after removing them', async ({ page }) => {
  // The end of the colleague's access alone may take the 75 seconds that docs/api.md gives it.
  test.setTimeout(240_000);

  const main = page.getByRole('main');
  const owner = newCustomer();
  const colleague = newCustomer();
  let organizationPage;
  let organization;
  let pigeonPage;
  let sign;

  const signInAgain = async (person) => {
    await openPage(page, '/login');
    await sendPassword(page, person);
    await expect(page.getByRole('button', { name: 'User menu' })).toBeVisible();
  };

  await test.step('the owner signs up, creates their organization and pays', async () => {
    await signUpAndVerify(page, owner);
    await sendPassword(page, owner);
    await acceptTerms(page);
    await createPaidOrganization(page, 'Harbour Lights');
    organizationPage = page.url();
    organization = new URL(organizationPage).pathname;
  });

  await test.step('the owner creates a flock', async () => {
    await page.getByRole('link', { name: 'Dashboard', exact: true }).click();
    await createFlock(page, 'Pier signs');
  });

  await test.step('the owner moves the flock into the organization', async () => {
    await transferFlock(page, 'Harbour Lights');
  });

  await test.step("the owner registers a device in the organization's flock", async () => {
    const { token } = await createPigeon(page, 'Pier 4 sign');
    sign = device({ endpoint: await copiedEndpoint(page), token });
    pigeonPage = page.url();
    expect((await sign.readShadow()).target_config).toEqual({});
  });

  await test.step('the owner invites a colleague as an admin', async () => {
    await openPage(page, organizationPage);
    const form = main.locator('form')
      .filter({ has: page.getByPlaceholder('teammate@example.com') });
    await form.getByPlaceholder('teammate@example.com').fill(colleague.email);
    await form.getByRole('combobox').selectOption({ label: 'admin' });
    await form.getByRole('button', { name: 'Send invite' }).click();
    await page.getByRole('button', { name: 'Done' }).click();
    await signOut(page);
  });

  await test.step('the colleague signs up and accepts the invitation in their mail', async () => {
    await signUpAndVerify(page, colleague);
    await sendPassword(page, colleague);
    await acceptTerms(page);
    await expect(main.getByRole('heading', { name: 'Welcome to PidgeIoT' })).toBeVisible();
    await openPage(page, await mailedInvitation(colleague.email));
    await main.getByRole('button', { name: 'Accept invitation' }).click();
    await expect(main.getByText('Welcome to Harbour Lights.')).toBeVisible();
  });

  await test.step('the colleague changes a setting of the device', async () => {
    await openPage(page, pigeonPage);
    const shadow = main.locator('section')
      .filter({ has: page.getByRole('heading', { name: 'Shadow', exact: true }) });
    await shadow.getByRole('button', { name: 'Edit', exact: true }).click();
    const editor = page.getByRole('dialog').filter({ hasText: 'Configure Pigeon Shadow' });
    await editor.getByRole('textbox').fill('{ "lamp_scene": "amber" }');
    await editor.getByRole('button', { name: 'Save Changes' }).click();
    await expect(editor).toBeHidden();
    await expect(shadow.getByText('"lamp_scene": "amber"')).toBeVisible();
    await signOut(page);
  });

  await test.step('the device receives the setting', async () => {
    expect((await sign.readShadow()).target_config).toEqual({ lamp_scene: 'amber' });
  });

  await test.step('the owner removes the colleague from the organization', async () => {
    await signInAgain(owner);
    await openPage(page, organizationPage);
    await main.getByRole('row').filter({ hasText: colleague.email })
      .getByRole('button', { name: 'Remove' }).click();
    await page.getByRole('button', { name: 'Remove Member' }).click();
    await expect(main.getByRole('heading', { name: 'Members (1)' })).toBeVisible();
  });

  await test.step('the owner opens the page anew and reads who did what', async () => {
    await untilAtRest(page, () => openPage(page, organizationPage));
    // No document gives the words of an entry, so each is known by its place, the newest first.
    const [removed, changed, joined, invited] = [0, 1, 2, 3]
      .map((place) => entriesWith(page).nth(place));
    // Whether it names the colleague by their address is not documented.
    await expect(removed, 'the removal').toContainText(owner.email);
    await expect(changed, 'the change of the device').toContainText(colleague.email);
    await expect(changed, 'the change of the device').toContainText('Pier 4 sign');
    await expect(changed, 'the change of the device').toContainText('lamp_scene');
    await expect(joined, 'the joining').toContainText(colleague.email);
    await expect(invited, 'the invitation').toContainText(owner.email);
    await expect(invited, 'the invitation').toContainText(colleague.email);
    // Of a config only the keys are kept.
    await expect(entriesWith(page, 'amber')).toHaveCount(0);
    // The record keeps the address; the table of members does not.
    await expect(main.getByRole('heading', { name: 'Members (1)' })).toBeVisible();
    await expect(main.getByRole('row').filter({ hasText: colleague.email })).toHaveCount(0);
  });
  await keepsTheLayoutRules(page);

  await test.step('the owner signs out', async () => {
    await openPage(page, organizationPage);
    await signOut(page);
  });

  await test.step('the colleague finds neither the record nor the device', async () => {
    await signInAgain(colleague);
    for (const route of [organization, `${organization}/activity`]) {
      await expect
        .poll(() => statusFor(page, route), {
          message: `the colleague is refused ${route}`, timeout: 90_000, intervals: [1_000],
        })
        .toBe(403);
    }
    // The page may look the same while it waits, so its answer is read.
    const answer = page.waitForResponse((reply) =>
      reply.request().resourceType() === 'fetch' && new URL(reply.url()).pathname === organization);
    await untilAtRest(page, () => openPage(page, organizationPage));
    expect((await answer).status(), 'the answer the page got').toBe(403);
    await expect(main.getByRole('heading', { name: 'Organization unavailable' })).toBeVisible();
    for (const text of ['Pier 4 sign', 'lamp_scene', owner.email]) {
      await expect(main).not.toContainText(text);
    }
  });
});
