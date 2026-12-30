import { readAs } from '../support/browser/access-card.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { waitUntilStill } from '../support/browser/org-visits.js';
import { letIn, newPaidOrganization, untilAtRest } from '../support/browser/roles-organization.js';
import { become, newPerson, send } from '../support/browser/roles-people.js';
import { openPage } from '../support/browser/signin-customer.js';
import { expect, test } from '../support/browser/test.js';

// What someone may change follows from their role, so nobody here is the shared customer.
test.use({ storageState: { cookies: [], origins: [] } });

test('a member edits a shared dashboard and a viewer copies it', async ({ page }) => {
  const main = page.getByRole('main');
  const button = (name) => main.getByRole('button', { name, exact: true });
  const title = (name) => main.getByRole('heading', { name, exact: true });
  const widgets = main.getByRole('heading', { level: 2 });
  const sharedWith = main.getByRole('combobox', { name: 'Belongs to' })
    .getByRole('option', { name: /Harbour Lights/ });
  const editor = page.getByRole('dialog').filter({ hasText: 'Add widget' });
  // What the member finds on the page while editing. A note has an Edit of its own.
  const changes = [
    button('Edit'), button('Save'), button('Add widget'), button('Remove'), button('Move up'),
    button('Move down'), button('Delete dashboard'),
    main.getByRole('combobox', { name: 'Widget size' }),
    main.getByRole('textbox', { name: 'Dashboard name' }),
  ];
  const open = async (person, address) => {
    await become(page, person);
    await untilAtRest(page, () => openPage(page, address));
  };
  const showsWhatTheMemberSaved = async () => {
    await expect(widgets).toHaveText(['Who to call', 'Where the keys are']);
    await expect(main.getByText('Call the pier office at ext 412.', { exact: true }))
      .toBeVisible();
    await expect(main.getByText('In the box by the gate.', { exact: true })).toBeVisible();
  };
  let owner;
  let member;
  let organization;
  let address;

  await test.step('an organization shares a dashboard with one note', async () => {
    owner = await newPerson(page);
    organization = (await newPaidOrganization(page, 'Harbour Lights', 'growth')).id;
    member = await letIn(page, owner, organization, 'member');
    await become(page, owner);
    const made = await send(page, 'POST', '/dashboards', 201, {
      name: 'Pier office',
      org_id: organization,
      layout: {
        v: 1,
        widgets: [{
          id: 'w1', kind: 'text', size: 'half', title: 'Who to call',
          text: 'Call the pier office at ext 412.',
        }],
      },
    });
    address = `/dashboards/${made.json().id}`;
  });

  await test.step('a member may make a dashboard the organization shares', async () => {
    await open(member, '/dashboards');
    await button('New dashboard').click();
    await expect(sharedWith).toHaveCount(1);
  });

  await test.step('the member opens the shared one, renames it and adds a note', async () => {
    await open(member, address);
    await expect(title('Pier office')).toBeVisible();
    await button('Edit').click();
    await main.getByRole('textbox', { name: 'Dashboard name' }).fill('Night shift');
    await button('Add widget').click();
    await editor.getByRole('combobox', { name: 'Widget kind' })
      .selectOption({ label: 'Text note' });
    await editor.getByRole('textbox', { name: 'Title (optional)' }).fill('Where the keys are');
    await editor.getByRole('textbox', { name: 'Text', exact: true })
      .fill('In the box by the gate.');
    await editor.getByRole('button', { name: 'Add', exact: true }).click();
    await expect(widgets).toHaveText(['Who to call', 'Where the keys are']);
    for (const control of changes) await expect(control.first()).toBeVisible();
    // The buttons still change colour after the dialog closes.
    await waitUntilStill(page);
  });
  await expectGoodLayout(page);

  await test.step('after a reload it is as the member saved it', async () => {
    await untilAtRest(page, () => button('Save').click());
    await open(member, address);
    await expect(title('Night shift')).toBeVisible();
    await showsWhatTheMemberSaved();
  });

  await test.step('someone let in to look reads it and finds nothing that edits it', async () => {
    const viewer = await letIn(page, owner, organization, 'viewer');
    await open(viewer, '/dashboards');
    await button('New dashboard').click();
    await expect(main.getByRole('combobox', { name: 'Belongs to' })).toBeVisible();
    await expect(sharedWith).toHaveCount(0);
    await open(viewer, address);
    await expect(title('Night shift')).toBeVisible();
    await showsWhatTheMemberSaved();
    for (const control of changes) await expect(control).toHaveCount(0);
  });
  await expectGoodLayout(page);

  await test.step('they copy it, and the copy is theirs to edit', async () => {
    await untilAtRest(page, () => button('Copy to my dashboards').click());
    await expect(title('Night shift (copy)')).toBeVisible();
    await showsWhatTheMemberSaved();
    await button('Edit').click();
    await main.getByRole('textbox', { name: 'Dashboard name' }).fill('My night shift');
    await untilAtRest(page, () => button('Save').click());
    await untilAtRest(page, () => openPage(page, page.url()));
    await expect(title('My night shift')).toBeVisible();
    await showsWhatTheMemberSaved();
  });

  await test.step('the copy is personal, and the shared one is as it was', async () => {
    const seen = (await readAs(page, '/dashboards'))
      .map(({ name, org_id: holder, can_edit: editable }) => [name, holder ?? null, editable]);
    expect(seen.sort()).toEqual([
      ['My night shift', null, true], ['Night shift', organization, false],
    ]);
  });
});
