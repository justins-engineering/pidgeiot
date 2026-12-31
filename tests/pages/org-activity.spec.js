import {
  entriesWith, keepsTheLayoutRules, registerPigeon, showOlderUntil,
} from '../support/browser/activity.js';
import { signUpAndSignIn } from '../support/browser/customer.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { newOrganizationFlock } from '../support/browser/org-firmware.js';
import {
  letIn, newPaidOrganization, openOrganization, untilAtRest,
} from '../support/browser/roles-organization.js';
import { become, newPerson, send } from '../support/browser/roles-people.js';
import { openPage } from '../support/browser/signin-customer.js';
import { expect, test } from '../support/browser/test.js';

// Who may read the record follows from their role, so nobody here is the shared customer.
test.use({ storageState: { cookies: [], origins: [] } });

test('an owner and an admin read who did what', async ({ page }) => {
  let owner;
  let admin;
  let member;
  let organization;
  let pigeon;

  const readsWhoDidWhat = async () => {
    // The admin registered the pigeon and wrote its config.
    await expect(entriesWith(page, admin.email, 'Pier 4 sign')).toHaveCount(2);
    await expect(entriesWith(page, admin.email, 'Pier 4 sign', 'lamp_level')).toHaveCount(1);
    await expect(entriesWith(page, owner.email, 'Pier 4 sign')).toHaveCount(1);
    await expect(entriesWith(page, member.email, 'Breakwater lamp')).toHaveCount(1);
  };

  await test.step('an owner has a paid organization with an admin and a member', async () => {
    owner = await newPerson(page);
    organization = (await newPaidOrganization(page, 'Harbour Lights', 'growth')).id;
    admin = await letIn(page, owner, organization, 'admin');
    member = await letIn(page, owner, organization, 'member');
  });

  await test.step('the admin registers a pigeon and writes its config', async () => {
    await become(page, owner);
    const flock = await newOrganizationFlock(page, organization, 'Pier signs');
    pigeon = { other: await registerPigeon(page, flock, 'Breakwater lamp') };
    await become(page, admin);
    pigeon.id = await registerPigeon(page, flock, 'Pier 4 sign');
    await send(page, 'PUT', `/pigeons/${pigeon.id}/shadow`, 200,
      { target_config: { lamp_level: 40 } });
  });

  await test.step('the member asks to delete another pigeon and is refused', async () => {
    await become(page, member);
    await send(page, 'DELETE', `/pigeons/${pigeon.other}`, 403);
  });

  await test.step("the owner deletes the admin's pigeon and reads who did what", async () => {
    await become(page, owner);
    await send(page, 'DELETE', `/pigeons/${pigeon.id}`, 200);
    await openOrganization(page, owner, organization);
    await readsWhoDidWhat();
  });

  await test.step('the admin reads the same', async () => {
    await openOrganization(page, admin, organization);
    await readsWhoDidWhat();
  });
  await keepsTheLayoutRules(page);
});

test('older entries come when they are asked for', async ({ page }) => {
  // How much of a long name is kept is not documented, so an entry is found by its beginning.
  const beginning = (name) => name.slice(0, 20);
  const pigeon = 'Breakwater'.repeat(10);
  const invited = `${'harbour-visitor-'.repeat(4)}@example.com`;
  const names = Array.from({ length: 52 }, (_, n) =>
    `Harbour Lights ${String(n + 1).padStart(2, '0')}`);
  const namingThePigeon = entriesWith(page, beginning(pigeon));
  let organization;

  await test.step('an owner has had a pigeon with a long name', async () => {
    // The sign-up through the forms makes the longest address.
    await signUpAndSignIn(page);
    organization = (await newPaidOrganization(page, 'Harbour Lights', 'builder')).id;
    const flock = await newOrganizationFlock(page, organization, 'Pier signs');
    const id = await registerPigeon(page, flock, pigeon);
    // Refused, in case the page says so beside the name.
    await send(page, 'PUT', `/pigeons/${id}/shadow`, 400,
      { target_config: { flock_firmware_repush: 1 } });
    await send(page, 'DELETE', `/pigeons/${id}`, 200);
  });

  await test.step('they invite a long address and take the invitation back', async () => {
    const { invite } = (await send(page, 'POST', `/orgs/${organization}/invites`, 201,
      { email: invited, role: 'member' })).json();
    await send(page, 'DELETE', `/orgs/${organization}/invites/${invite.id}`, 200);
  });

  await test.step('they rename the organization 52 times', async () => {
    for (const name of names) await send(page, 'PUT', `/orgs/${organization}`, 200, { name });
  });

  await test.step('they reach the three changes of the pigeon, almost the oldest', async () => {
    await untilAtRest(page, () => openPage(page, `/orgs/${organization}`));
    await showOlderUntil(page, namingThePigeon.nth(2));
    await expect(namingThePigeon).toHaveCount(3);
    await expect(entriesWith(page, beginning(invited))).not.toHaveCount(0);
  });

  await test.step('no change is missing and none is there twice', async () => {
    const entries = await entriesWith(page).allInnerTexts();
    // An entry of a rename may hold the name before it or after it. Either way 51 are there.
    const missing = names.slice(0, 51)
      .filter((name) => !entries.some((entry) => entry.includes(name)));
    expect(missing, 'the names that no entry holds').toEqual([]);
    // No two of these changes do the same to the same thing.
    const repeated = entries.filter((entry, place) => entries.indexOf(entry) !== place);
    expect(repeated, 'the entries that are there twice').toEqual([]);
  });

  await test.step('long names stay inside the card', () => keepsTheLayoutRules(page));
});

test('a member and a view-only colleague see no record', async ({ page }) => {
  const main = page.getByRole('main');
  const answers = [];
  let owner;
  let member;
  let viewer;
  let organization;

  await test.step('an owner has a member, a view-only colleague and a deleted pigeon', async () => {
    owner = await newPerson(page);
    organization = (await newPaidOrganization(page, 'Harbour Lights', 'growth')).id;
    member = await letIn(page, owner, organization, 'member');
    viewer = await letIn(page, owner, organization, 'viewer');
    await become(page, owner);
    const flock = await newOrganizationFlock(page, organization, 'Pier signs');
    const pigeon = await registerPigeon(page, flock, 'Pier 4 sign');
    await send(page, 'DELETE', `/pigeons/${pigeon}`, 200);
  });

  page.on('response', (response) => {
    const { pathname } = new URL(response.url());
    if (pathname === `/orgs/${organization}/activity`) answers.push(response.status());
  });
  const seesNoRecord = async (person) => {
    await openOrganization(page, person, organization);
    await expect(main.getByRole('heading', { name: 'Harbour Lights', exact: true })).toBeVisible();
    await expect(main).not.toContainText('Pier 4 sign');
    expect(answers, "the backend's answers to the page's requests for the record")
      .not.toContain(200);
  };

  await test.step('the member finds no trace of the pigeon', () => seesNoRecord(member));
  await expectGoodLayout(page);
  await test.step('nor does the view-only colleague', () => seesNoRecord(viewer));
  await expectGoodLayout(page);
});
