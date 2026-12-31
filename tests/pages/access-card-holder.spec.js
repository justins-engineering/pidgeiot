import { accessCard, showOnly } from '../support/browser/access-card.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { waitUntilStill } from '../support/browser/org-visits.js';
import { letIn, newPaidOrganization } from '../support/browser/roles-organization.js';
import { become, newPerson, send } from '../support/browser/roles-people.js';
import { newBusyPigeon, openPigeon } from '../support/browser/roles-pigeon.js';
import { expect, test } from '../support/browser/test.js';

// What someone sees follows from their role, so nobody here is the shared customer.
test.use({ storageState: { cookies: [], origins: [] } });

// docs/api.md writes the name with a capital, and the page writes every role small.
const VIEW_ONLY = /^view-only$/i;

const holders = (page) => accessCard(page).getByRole('row').filter({ has: page.getByRole('cell') });

/** The layout check of the card alone: elsewhere on this page the label of a button is cut off. */
async function cardKeepsTheLayoutRules(page) {
  await showOnly(accessCard(page));
  // Hiding the rest starts transitions.
  await waitUntilStill(page);
  await expectGoodLayout(page);
}

test('the access card does not call the organization the reader', async ({ page }) => {
  let owner;
  let member;
  let organization;
  let pigeon;

  const namesTheOrganization = async () => {
    await expect(holders(page)).toHaveCount(1);
    await expect(holders(page)).toContainText(organization);
    // It may stand there until the page knows the reader's organizations.
    await expect(accessCard(page).getByText(/^you$/i)).toHaveCount(0);
  };

  await test.step('an organization with a member has a pigeon', async () => {
    owner = await newPerson(page);
    organization = (await newPaidOrganization(page, 'Harbour Lights', 'growth')).id;
    member = await letIn(page, owner, organization, 'member');
    await become(page, owner);
    pigeon = await newBusyPigeon(page, organization, 'Pier 4 sign');
  });

  await test.step('the owner finds the organization on the card, and not "You"', async () => {
    await openPigeon(page, owner, pigeon);
    await namesTheOrganization();
  });
  await cardKeepsTheLayoutRules(page);

  await test.step('so does the member', async () => {
    await openPigeon(page, member, pigeon);
    await namesTheOrganization();
    await expect(holders(page).getByRole('cell', { name: 'member', exact: true })).toBeVisible();
  });
  await cardKeepsTheLayoutRules(page);

  await test.step('so does someone let in to look, whose role reads view-only', async () => {
    const viewer = await letIn(page, owner, organization, 'viewer');
    await openPigeon(page, viewer, pigeon);
    await namesTheOrganization();
    await expect(holders(page).getByRole('cell', { name: VIEW_ONLY })).toBeVisible();
  });
  await cardKeepsTheLayoutRules(page);
});

test('a friend finds their own row on the access card', async ({ page }) => {
  const main = page.getByRole('main');
  const card = (heading) => main.locator('section')
    .filter({ has: page.getByRole('heading', { name: heading, exact: true }) });
  const button = (within, name) => within.getByRole('button', { name, exact: true });
  const alert = card('Alerts').getByRole('row').filter({ hasText: 'Battery low' });
  // Controls of what docs/api.md marks "owner" or "member". Left out are those that show only in a
  // state this pigeon is not in: "Re-push firmware" needs an image, "Use the flock's value" a flock
  // config, "Remove the stored dictionary" a dictionary and "Resume" a suspension.
  const changes = {
    'upload firmware': button(main, 'Upload Firmware'),
    'move to another flock': main.getByRole('combobox', { name: 'Destination flock' }),
    'refresh the token': button(card('Connector'), 'Refresh Token'),
    'set the telemetry endpoint': button(card('Telemetry Endpoint'), 'Configure'),
    'type a shell command': card('Diagnostic Shell').getByRole('textbox'),
    'delete the pigeon': button(main, 'Delete Pigeon'),
    'edit the name': button(card('Info'), 'Edit'),
    'suspend': button(card('Suspension'), 'Suspend'),
    'add an alert': button(card('Alerts'), 'Add Alert'),
    'switch an alert off': alert.getByRole('checkbox'),
    'edit an alert': button(alert, 'Edit'),
    'delete an alert': button(alert, 'Delete'),
    'edit the shadow': button(card('Shadow'), 'Edit'),
    'upload a log dictionary': button(card('Device Logs'), 'Choose File'),
  };
  let owner;
  let friend;
  let friendId;
  let pigeon;

  await test.step('a friend has an account, whose id their own organization tells', async () => {
    friend = await newPerson(page);
    const { id } = (await send(page, 'POST', '/orgs', 201, { name: 'Ferry Crew' })).json();
    const { members } = (await send(page, 'GET', `/orgs/${id}`, 200)).json();
    [{ user_id: friendId }] = members;
    expect(friendId, 'a person has an id').toMatch(/^[0-9a-f-]{36}$/);
  });

  await test.step('an owner lets the friend look at a pigeon of their own', async () => {
    owner = await newPerson(page);
    const flock = (await send(page, 'POST', '/flocks', 201, { name: 'Porch lights' })).json().id;
    await send(page, 'POST', '/flocks', 201, { name: 'Garden lights' });
    const { id } = (await send(page, 'POST', '/flock/pigeons', 201, {
      flock_id: flock, name: 'Porch 1', connector: { Https: { endpoint: '', token: '' } },
    })).json().pigeon;
    await send(page, 'POST', `/pigeons/${id}/alerts`, 201, {
      name: 'Battery low',
      condition: { Threshold: { key: 'battery', comparator: 'Lt', value: 20 } },
      channel: { Email: { to: [] } },
    });
    await send(page, 'POST', `/pigeons/${id}/acl`, 200, { entity_id: friendId, role: 'viewer' });
    pigeon = { address: `/flocks/${flock}/pigeons/${id}` };
  });

  // So that a control the friend lacks is known to be looked for where it stands.
  await test.step('the owner finds every control that changes it', async () => {
    await openPigeon(page, owner, pigeon);
    for (const [what, control] of Object.entries(changes)) {
      await expect(control, what).toBeVisible();
      await expect(control, what).toBeEnabled();
    }
  });

  await test.step('the friend finds themselves on the card, view-only', async () => {
    await openPigeon(page, friend, pigeon);
    await expect(main.getByRole('heading', { name: 'Porch 1', exact: true })).toBeVisible();
    await expect(holders(page)).toHaveCount(1);
    await expect(holders(page)).toContainText(friendId);
    await expect(holders(page).getByRole('cell', { name: VIEW_ONLY })).toBeVisible();
  });

  await test.step('they read the alert and find nothing that changes the pigeon', async () => {
    await expect(alert).toBeVisible();
    for (const [what, control] of Object.entries(changes)) {
      await expect(control.and(page.locator(':enabled')), what).toHaveCount(0);
    }
  });
  await cardKeepsTheLayoutRules(page);
});
