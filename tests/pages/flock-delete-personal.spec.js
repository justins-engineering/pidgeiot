import { expectGoodLayout } from '../support/browser/layout.js';
import { newTaggedPigeon } from '../support/browser/org-firmware.js';
import { waitUntilStill } from '../support/browser/org-visits.js';
import { untilAtRest } from '../support/browser/roles-organization.js';
import { newPerson, send } from '../support/browser/roles-people.js';
import { BOARD } from '../support/browser/roles-pigeon.js';
import { openPage } from '../support/browser/signin-customer.js';
import { expect, test } from '../support/browser/test.js';

// Deletes a flock, so it has a customer of its own.
test.use({ storageState: { cookies: [], origins: [] } });

test('a customer deletes a flock of their own and its images go with it', async ({ page }) => {
  const main = page.getByRole('main');
  const flockLink = (name) => main.getByRole('link', { name });
  const dangerZone = main.locator('section section')
    .filter({ has: page.getByRole('heading', { name: 'Danger Zone', exact: true }) });
  const confirmation = page.getByRole('dialog');
  const deleteButton = (within) => within.getByRole('button', { name: 'Delete Flock' });
  let pigeon;
  // An image is bound to a pigeon only while no other catalog holds the same bytes, so the answer
  // tells whether the catalog of "Porch signs" still holds them.
  let bindInGarden;

  await test.step('a customer has the same image in two flocks, one with a pigeon', async () => {
    await newPerson(page);
    const newFlock = async (name) =>
      (await send(page, 'POST', '/flocks', 201, { name })).json().id;
    const porch = await newFlock('Porch signs');
    const garden = await newFlock('Garden signs');
    const { address } = await newTaggedPigeon(page, garden, 'Gate sign', BOARD);
    pigeon = address.split('/').at(-1);

    const query = new URLSearchParams({ version: '2.3.0', board: BOARD });
    // Any bytes are an image to the backend. The flock's id makes them this run's own.
    const upload = async (flock) => (await send(page, 'POST', `/flocks/${flock}/firmware?${query}`,
      200, `a porch image of ${porch}`)).json();
    await upload(porch);
    const { id } = await upload(garden);
    bindInGarden = (status) => send(page, 'PUT', `/flocks/${garden}/firmware/${id}/binding`,
      status, { pigeon_id: pigeon });
  });

  await test.step('the image cannot be bound while both flocks hold it', async () => {
    await bindInGarden(409);
  });

  await test.step('they open the flock without a pigeon', async () => {
    await openPage(page, '/flocks');
    await expect(flockLink('Garden signs')).toBeVisible();
    await untilAtRest(page, () => flockLink('Porch signs').click());
    await expect(main.getByRole('heading', { level: 1 })).toHaveText('Porch signs');
    await expect(deleteButton(dangerZone)).toBeEnabled();
  });
  await expectGoodLayout(page);

  await test.step('they ask to delete it, and the page wants its name', async () => {
    await deleteButton(dangerZone).click();
    await confirmation.getByRole('textbox').fill('Porch signs');
    await expect(deleteButton(confirmation)).toBeEnabled();
    await waitUntilStill(page);
  });
  await expectGoodLayout(page);

  await test.step('they confirm, and only the other flock is left', async () => {
    await untilAtRest(page, () => deleteButton(confirmation).click());
    await untilAtRest(page, () => openPage(page, '/flocks'));
    await expect(flockLink('Garden signs')).toBeVisible();
    await expect(flockLink('Porch signs')).toHaveCount(0);
  });

  await test.step('the image went with the flock, so the other one can be bound', async () => {
    const image = (await bindInGarden(200)).json();
    expect(image.bound_pigeon_id).toBe(pigeon);
  });
});
