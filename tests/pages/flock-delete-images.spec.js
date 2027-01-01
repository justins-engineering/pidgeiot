import { expectGoodLayout } from '../support/browser/layout.js';
import { newOrganizationFlock, uploadNewImage } from '../support/browser/org-firmware.js';
import { waitUntilStill } from '../support/browser/org-visits.js';
import { newPaidOrganization, untilAtRest } from '../support/browser/roles-organization.js';
import { newPerson, send } from '../support/browser/roles-people.js';
import { BOARD } from '../support/browser/roles-pigeon.js';
import { openPage } from '../support/browser/signin-customer.js';
import { expect, test } from '../support/browser/test.js';

// Deletes a flock, so it has an organization of its own.
test.use({ storageState: { cookies: [], origins: [] } });

test("an owner deletes an organization's flock and its images stay", async ({ page }) => {
  const main = page.getByRole('main');
  const flockLink = (name) => main.getByRole('link', { name });
  const dangerZone = main.locator('section section')
    .filter({ has: page.getByRole('heading', { name: 'Danger Zone', exact: true }) });
  const confirmation = page.getByRole('dialog');
  const deleteButton = (within) => within.getByRole('button', { name: 'Delete Flock' });
  let other;
  let image;

  await test.step('an organization has two empty flocks and an image from the first', async () => {
    await newPerson(page);
    const { id } = await newPaidOrganization(page, 'Harbour Lights', 'growth');
    const first = await newOrganizationFlock(page, id, 'Pier signs');
    other = await newOrganizationFlock(page, id, 'Harbour signs');
    image = await uploadNewImage(page, first, '4.2.0', BOARD);
  });

  await test.step('the owner opens the first of the two', async () => {
    await openPage(page, '/flocks');
    await expect(flockLink('Harbour signs')).toBeVisible();
    await untilAtRest(page, () => flockLink('Pier signs').click());
    await expect(main.getByRole('heading', { level: 1 })).toHaveText('Pier signs');
    await expect(deleteButton(dangerZone)).toBeEnabled();
  });
  await expectGoodLayout(page);

  await test.step('they ask to delete it, and the page wants its name', async () => {
    await deleteButton(dangerZone).click();
    await confirmation.getByRole('textbox').fill('Pier signs');
    await expect(deleteButton(confirmation)).toBeEnabled();
    await waitUntilStill(page);
  });
  await expectGoodLayout(page);

  await test.step('they confirm, and only the other flock is left', async () => {
    await untilAtRest(page, () => deleteButton(confirmation).click());
    await untilAtRest(page, () => openPage(page, '/flocks'));
    await expect(flockLink('Harbour signs')).toBeVisible();
    await expect(flockLink('Pier signs')).toHaveCount(0);
  });

  await test.step('the image is still in the catalog of the organization', async () => {
    const images = (await send(page, 'GET', `/flocks/${other}/firmware`, 200)).json();
    expect(images.map(({ version, sha256 }) => ({ version, sha256 })))
      .toEqual([{ version: image.version, sha256: image.sha256 }]);
  });
});
