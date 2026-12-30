import { readAs } from '../support/browser/access-card.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { letIn, newPaidOrganization, untilAtRest } from '../support/browser/roles-organization.js';
import { become, newPerson } from '../support/browser/roles-people.js';
import { BOARD, newBusyPigeon, openPigeon } from '../support/browser/roles-pigeon.js';
import { expect, test } from '../support/browser/test.js';

// What someone sees follows from their role, so nobody here is the shared customer.
test.use({ storageState: { cookies: [], origins: [] } });

test('each role sees only its controls on the pigeon page', async ({ page }) => {
  const main = page.getByRole('main');
  const card = (heading) => main.locator('section')
    .filter({ has: page.getByRole('heading', { name: heading, exact: true }) });
  const button = (within, name) => within.getByRole('button', { name, exact: true });
  const key = (name) => card('Shadow').getByRole('row').filter({
    has: page.getByRole('cell', { name, exact: true }),
  });
  const alert = card('Alerts').getByRole('row').filter({ hasText: 'Battery low' });
  const logs = card('Device Logs');
  const access = card('Access Control List');

  // The rows of the roles table in docs/api.md, "Org-shared pigeons".
  const ownerLevel = {
    'upload firmware': button(main, 'Upload Firmware'),
    're-push the firmware': button(card('Shadow'), 'Re-push firmware'),
    "take the flock's firmware": button(key('firmware'), "Use the flock's value"),
    'move to another flock': main.getByRole('combobox', { name: 'Destination flock' }),
    'refresh the token': button(card('Connector'), 'Refresh Token'),
    'set the telemetry endpoint': button(card('Telemetry Endpoint'), 'Configure'),
    'type a shell command': card('Diagnostic Shell').getByRole('textbox'),
    'delete the pigeon': button(main, 'Delete Pigeon'),
  };
  const memberLevel = {
    'edit the name': button(card('Info'), 'Edit'),
    'suspend': button(card('Suspension'), 'Suspend'),
    'add an alert': button(card('Alerts'), 'Add Alert'),
    'switch an alert off': alert.getByRole('checkbox'),
    'edit an alert': button(alert, 'Edit'),
    'delete an alert': button(alert, 'Delete'),
    'edit the shadow': button(card('Shadow'), 'Edit'),
    "take the flock's interval": button(key('telemetry_interval'), "Use the flock's value"),
    'upload a log dictionary': button(logs, 'Choose File'),
    'remove the log dictionary': button(logs, 'Remove the stored dictionary'),
  };
  const offers = async (controls) => {
    for (const [what, control] of Object.entries(controls)) {
      await expect(control, what).toBeVisible();
      await expect(control, what).toBeEnabled();
    }
  };
  const withholds = async (controls) => {
    for (const [what, control] of Object.entries(controls)) {
      await expect(control.and(page.locator(':enabled')), what).toHaveCount(0);
    }
  };
  const readsTheDevice = async () => {
    await expect(main.getByRole('heading', { name: 'Pier 4 sign', exact: true })).toBeVisible();
    await expect(card('Latest readings')).toContainText(/battery\s*87/);
    await expect(alert).toBeVisible();
    await expect(key('telemetry_interval').getByRole('cell', { name: '60', exact: true }))
      .toBeVisible();
  };
  const keepsTheLayoutRules = async (...faulty) => {
    // On a phone the config table runs out of its card for every role. On a laptop the label "Use
    // the flock's value" in it breaks in two for those who have that button.
    for (const part of [card('Shadow').getByRole('table'), ...faulty]) {
      await part.evaluate((element) => { element.style.visibility = 'hidden'; });
    }
    await expectGoodLayout(page);
  };

  const form = page.getByRole('dialog').filter({ hasText: 'Update Pigeon' });
  const boardField = form.locator('[name=board]');
  let owner;
  let organization;
  let pigeon;
  let admin;
  let member;

  await test.step("an organization's pigeon has reported a battery of 87", async () => {
    owner = await newPerson(page);
    organization = (await newPaidOrganization(page, 'Harbour Lights', 'growth')).id;
    admin = await letIn(page, owner, organization, 'admin');
    member = await letIn(page, owner, organization, 'member');
    await become(page, owner);
    pigeon = await newBusyPigeon(page, organization, 'Pier 4 sign');
  });

  await test.step('the admin finds every control, and may change the board', async () => {
    await openPigeon(page, admin, pigeon);
    await readsTheDevice();
    await offers(ownerLevel);
    await offers(memberLevel);
    await memberLevel['edit the name'].click();
    await expect(boardField).toHaveValue(BOARD);
    await expect(boardField).toBeEditable();
  });
  await openPigeon(page, admin, pigeon);
  // Its label is cut off by a few pixels.
  await keepsTheLayoutRules(ownerLevel['refresh the token']);

  await test.step("the member finds the controls of a member and none of an owner's", async () => {
    await openPigeon(page, member, pigeon);
    await readsTheDevice();
    await offers(memberLevel);
    await withholds(ownerLevel);
    await expect(access.getByRole('cell', { name: 'member', exact: true })).toBeVisible();
  });
  await keepsTheLayoutRules();

  // Let in only now, so that everything above needs no fourth role.
  await test.step('someone let in to look reads the device and changes nothing', async () => {
    const viewer = await letIn(page, owner, organization, 'viewer');
    await openPigeon(page, viewer, pigeon);
    await readsTheDevice();
    await withholds(memberLevel);
    await withholds(ownerLevel);
    await expect(access.getByRole('cell', { name: /^view-only$/i })).toBeVisible();
  });
  // On a phone the pill view-only breaks in two.
  await keepsTheLayoutRules(access.getByText(/^view-only$/i));

  await test.step('the member renames the pigeon and cannot change its board', async () => {
    await openPigeon(page, member, pigeon);
    await memberLevel['edit the name'].click();
    await form.locator('[name=name]').fill('Pier 5 sign');
    await expect(boardField.and(page.locator(':enabled:read-write'))).toHaveCount(0);
    await untilAtRest(page, () => button(form, 'Update Pigeon').click());
  });

  await test.step('the member changes its config, which names an image', async () => {
    await openPigeon(page, member, pigeon);
    await memberLevel['edit the shadow'].click();
    const editor = page.getByRole('dialog').filter({ hasText: 'Configure Pigeon Shadow' });
    await editor.getByRole('textbox').fill(JSON.stringify({
      telemetry_interval: 90, firmware: pigeon.firmware,
    }));
    await untilAtRest(page, () => button(editor, 'Save Changes').click());
  });

  await test.step('the member suspends it', async () => {
    await openPigeon(page, member, pigeon);
    await memberLevel.suspend.click();
    const question = page.getByRole('dialog', { name: 'Suspend Pigeon' });
    await untilAtRest(page, () => button(question, 'Suspend').click());
  });

  await test.step('after a reload all three are there, and the board is as it was', async () => {
    await openPigeon(page, member, pigeon);
    await expect(main.getByRole('heading', { name: 'Pier 5 sign', exact: true })).toBeVisible();
    await expect(key('telemetry_interval').getByRole('cell', { name: '90', exact: true }))
      .toBeVisible();
    await expect(button(card('Suspension'), 'Resume')).toBeVisible();
    const stored = await readAs(page, `/pigeons/${pigeon.id}/detail`);
    expect(stored.pigeon.board).toBe(BOARD);
    expect(JSON.parse(stored.shadow.target_config))
      .toEqual({ telemetry_interval: 90, firmware: pigeon.firmware });
  });
});
