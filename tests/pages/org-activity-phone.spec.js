import { entriesWith, showOlderUntil } from '../support/browser/activity.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { statusFor } from '../support/browser/maker-visits.js';
import { waitUntilStill } from '../support/browser/org-visits.js';
import { letIn, newPaidOrganization, untilAtRest } from '../support/browser/roles-organization.js';
import { become, newPerson, send } from '../support/browser/roles-people.js';
import { openPage } from '../support/browser/signin-customer.js';
import { expect, test } from '../support/browser/test.js';

// Who may read the record follows from their role, so nobody here is the shared customer.
test.use({ storageState: { cookies: [], origins: [] } });

test('an admin reads a long record on a phone, and a member finds none', async ({ page }) => {
  const main = page.getByRole('main');
  const older = main.getByRole('button', { name: /older/i });
  const laptop = page.viewportSize();
  const names = Array.from({ length: 52 }, (_, n) =>
    `Harbour Lights ${String(n + 1).padStart(2, '0')}`);
  let owner;
  let colleague;
  let organization;

  // The menu that shows who is signed in is not on a phone's screen, so people change on a laptop.
  const signInOnALaptop = async (person) => {
    await page.setViewportSize(laptop);
    await become(page, person);
  };
  const openOnAPhone = async () => {
    await page.setViewportSize({ width: 390, height: 844 });
    await untilAtRest(page, () => openPage(page, `/orgs/${organization}`));
  };
  /** The check of the whole page but the members: on a phone the select beside one is cut off. */
  const keepsTheLayoutRules = async () => {
    const members = main.getByRole('table').filter({ hasText: owner.email });
    const table = await members.elementHandle();
    await table.evaluate((element) => { element.style.visibility = 'hidden'; });
    // Hiding it starts transitions.
    await waitUntilStill(page);
    await expectGoodLayout(page);
    await table.evaluate((element) => { element.style.visibility = ''; });
    await waitUntilStill(page);
  };

  await test.step('an owner has a paid organization with an admin', async () => {
    owner = await newPerson(page);
    organization = (await newPaidOrganization(page, 'Harbour Lights', 'builder')).id;
    colleague = await letIn(page, owner, organization, 'admin');
  });

  await test.step('the admin renames it 52 times, and once to nothing', async () => {
    for (const name of names) await send(page, 'PUT', `/orgs/${organization}`, 200, { name });
    // Refused, in case the page says so beside the change.
    await send(page, 'PUT', `/orgs/${organization}`, 400, { name: ' ' });
  });

  await test.step('the admin opens the organization on a phone', async () => {
    await openOnAPhone();
    await keepsTheLayoutRules();
  });

  await test.step('the admin asks for older changes until the first one is there', async () => {
    await expect(older).toBeVisible();
    await showOlderUntil(page, entriesWith(page, names[0]));
    await expect(entriesWith(page, names[29])).not.toHaveCount(0);
    await keepsTheLayoutRules();
  });

  await test.step('the owner opens it on a phone', async () => {
    await signInOnALaptop(owner);
    await openOnAPhone();
    await expect(entriesWith(page, names[50])).not.toHaveCount(0);
    // The cards only an owner has: the business details, and the end of the organization.
    for (const name of ['Save details', 'Delete Organization']) {
      await expect(main.getByRole('button', { name, exact: true })).toBeVisible();
    }
    await keepsTheLayoutRules();
  });

  await test.step('the owner makes the admin a member', async () => {
    await page.setViewportSize(laptop);
    const { members } = (await send(page, 'GET', `/orgs/${organization}`, 200)).json();
    const { user_id: id } = members.find(({ email }) => email === colleague.email);
    await send(page, 'PUT', `/orgs/${organization}/members/${id}`, 200, { role: 'member' });
    await signInOnALaptop(colleague);
    await expect.poll(() => statusFor(page, `/orgs/${organization}/activity`),
      { message: "the backend's answer to a member who asks for the record", timeout: 30_000 })
      .toBe(403);
  });

  await test.step('the member opens it on a phone and finds no record', async () => {
    const answers = [];
    page.on('response', (response) => {
      const { pathname } = new URL(response.url());
      if (pathname === `/orgs/${organization}/activity`) answers.push(response.status());
    });
    await openOnAPhone();
    await expect(main.getByRole('heading', { name: names[51], exact: true })).toBeVisible();
    await expect(main).not.toContainText(names[29]);
    await expect(older.and(page.locator(':enabled'))).toHaveCount(0);
    expect(answers, "the backend's answers to the page's requests for the record")
      .not.toContain(200);
    await expectGoodLayout(page);
  });
});
