import { accessCard, readAs, showOnly } from '../support/browser/access-card.js';
import { createFlock, createPigeon } from '../support/browser/customer.js';
import { copiedEndpoint, device } from '../support/browser/device.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { mailedInvitation, reportReading } from '../support/browser/maker-visits.js';
import { transferFlock } from '../support/browser/organization.js';
import { waitUntilStill } from '../support/browser/org-visits.js';
import { untilAtRest } from '../support/browser/roles-organization.js';
import {
  acceptTerms, newCustomer, openPage, sendPassword, signOut, signUpAndVerify,
} from '../support/browser/signin-customer.js';
import { createPaidOrganization } from '../support/browser/signin-invite.js';
import { expect, test } from '../support/browser/test.js';

// docs/api.md writes the name with a capital, and the page writes every role small.
const VIEW_ONLY = /^view-only$/i;

test('a view-only colleague is made a member and sets up the device', async ({ page }) => {
  // A new role alone may take the 75 seconds that docs/api.md gives it.
  test.setTimeout(240_000);

  const main = page.getByRole('main');
  const card = (heading) => main.locator('section')
    .filter({ has: page.getByRole('heading', { name: heading, exact: true }) });
  const button = (within, name) => within.getByRole('button', { name, exact: true });
  const owner = newCustomer();
  const colleague = newCustomer();
  let organizationPage;
  let pigeonPage;
  let sign;
  let firstRead;

  // The rows of the roles table in docs/api.md, "Org-shared pigeons", that need no more than a
  // pigeon that has reported.
  const memberLevel = {
    'edit the name': button(card('Info'), 'Edit'),
    'suspend': button(card('Suspension'), 'Suspend'),
    'add an alert': button(card('Alerts'), 'Add Alert'),
    'edit the shadow': button(card('Shadow'), 'Edit'),
    'upload a log dictionary': button(card('Device Logs'), 'Choose File'),
  };
  const ownerLevel = {
    'upload firmware': button(main, 'Upload Firmware'),
    'refresh the token': button(card('Connector'), 'Refresh Token'),
    'set the telemetry endpoint': button(card('Telemetry Endpoint'), 'Configure'),
    'type a shell command': card('Diagnostic Shell').getByRole('textbox'),
    'delete the pigeon': button(main, 'Delete Pigeon'),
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

  const signInAgain = async (person) => {
    await openPage(page, '/login');
    await sendPassword(page, person);
    await expect(page.getByRole('button', { name: 'User menu' })).toBeVisible();
  };
  // At rest, so that a control the page lacks is not still on its way.
  const openAtRest = (address) => untilAtRest(page, () => openPage(page, address));
  const showsTheReading = async () => {
    await expect(main.getByRole('heading', { name: 'Pier 4 sign', exact: true })).toBeVisible();
    await expect(card('Latest readings').getByText('temp_c', { exact: true })).toBeVisible();
    await expect(card('Latest readings').getByText('21.5', { exact: true })).toBeVisible();
  };
  const keepsTheLayoutRules = async (part) => {
    await showOnly(part);
    // Hiding the rest starts transitions.
    await waitUntilStill(page);
    await expectGoodLayout(page);
  };

  await test.step('the owner signs up, creates their organization and pays', async () => {
    await signUpAndVerify(page, owner);
    await sendPassword(page, owner);
    await acceptTerms(page);
    await createPaidOrganization(page, 'Harbour Lights');
    organizationPage = page.url();
  });

  await test.step("the owner registers a device in the organization's flock", async () => {
    await page.getByRole('link', { name: 'Dashboard', exact: true }).click();
    await createFlock(page, 'Pier signs');
    await transferFlock(page, 'Harbour Lights');
    const { id, token } = await createPigeon(page, 'Pier 4 sign');
    sign = { id, token, endpoint: await copiedEndpoint(page) };
    pigeonPage = page.url();
  });

  await test.step('the device reports what it runs and a reading', async () => {
    firstRead = await device(sign).readShadow();
    expect(firstRead.target_config).toEqual({});
    await device(sign).reportShadow({ brightness: 40 }, firstRead.target_version);
    await reportReading(sign, { temp_c: '21.5' });
    // The backend may take a reading before it has stored it.
    await expect
      .poll(async () => (await readAs(page, `/pigeons/${sign.id}/telemetry`))
        .map(({ key, value }) => [key, value]))
      .toEqual([['temp_c', '21.5']]);
  });

  await test.step('the owner sees the reading and every control', async () => {
    await openAtRest(pigeonPage);
    await showsTheReading();
    await offers(memberLevel);
    await offers(ownerLevel);
  });

  await test.step('the owner invites a colleague with view-only access', async () => {
    await openPage(page, organizationPage);
    const form = main.locator('form')
      .filter({ has: page.getByPlaceholder('teammate@example.com') });
    await form.getByPlaceholder('teammate@example.com').fill(colleague.email);
    const choice = form.getByRole('option', { name: VIEW_ONLY });
    await expect(choice, 'the choice View-only').toHaveCount(1);
    await form.getByRole('combobox').selectOption({ label: await choice.innerText() });
    await button(form, 'Send invite').click();
    await button(page, 'Done').click();
    await signOut(page);
  });

  await test.step('the colleague signs up and accepts the invitation in their mail', async () => {
    await signUpAndVerify(page, colleague);
    await sendPassword(page, colleague);
    await acceptTerms(page);
    await expect(main.getByRole('heading', { name: 'Welcome to PidgeIoT' })).toBeVisible();
    await openPage(page, await mailedInvitation(colleague.email));
    await button(main, 'Accept invitation').click();
    await expect(main.getByText('Welcome to Harbour Lights.')).toBeVisible();
  });

  await test.step('the colleague finds the device and its reading', async () => {
    await openPage(page, '/flocks');
    await main.getByRole('link', { name: 'Pier signs' }).click();
    await main.getByRole('link', { name: 'Pier 4 sign' }).click();
    await showsTheReading();
  });

  await test.step('the colleague finds no control that changes the device', async () => {
    await openAtRest(pigeonPage);
    await showsTheReading();
    await withholds(memberLevel);
    await withholds(ownerLevel);
    await expect(accessCard(page).getByRole('cell', { name: VIEW_ONLY })).toBeVisible();
  });
  await keepsTheLayoutRules(accessCard(page));

  await test.step('the owner makes the colleague a member', async () => {
    await openPage(page, pigeonPage);
    await signOut(page);
    await signInAgain(owner);
    await openPage(page, organizationPage);
    const role = main.getByRole('row').filter({ hasText: colleague.email })
      .getByRole('combobox');
    await expect(role.locator('option:checked')).toHaveText(VIEW_ONLY);
    await untilAtRest(page, () => role.selectOption({ label: 'member' }));
    await openPage(page, organizationPage);
    await expect(role.locator('option:checked')).toHaveText('member');
    await signOut(page);
  });

  await test.step("the colleague finds a member's controls and none of an owner's", async () => {
    await signInAgain(colleague);
    await expect
      .poll(async () => (await readAs(page, `/pigeons/${sign.id}/detail`)).acl.role, {
        message: "the colleague's new role has arrived", timeout: 90_000, intervals: [1_000],
      })
      .toBe('member');
    await openAtRest(pigeonPage);
    await showsTheReading();
    await offers(memberLevel);
    await withholds(ownerLevel);
  });

  await test.step('the colleague sets another brightness for the device', async () => {
    await memberLevel['edit the shadow'].click();
    const editor = page.getByRole('dialog').filter({ hasText: 'Configure Pigeon Shadow' });
    await editor.getByRole('textbox').fill('{ "brightness": 85 }');
    await button(editor, 'Save Changes').click();
    await expect(editor).toBeHidden();
    await expect(card('Shadow').getByText('"brightness": 85')).toBeVisible();
  });

  await test.step('the device receives it with the token it has had all along', async () => {
    const shadow = await device(sign).readShadow();
    expect(shadow.target_config).toEqual({ brightness: 85 });
    expect(shadow.target_version).toBeGreaterThan(firstRead.target_version);
    // Only the device says what it runs, so its last report stands.
    expect(shadow.current_config).toEqual({ brightness: 40 });
  });

  await openAtRest(pigeonPage);
  await keepsTheLayoutRules(card('Shadow'));
});
