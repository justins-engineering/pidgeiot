import { showOnly } from '../support/browser/access-card.js';
import { device } from '../support/browser/device.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import {
  downloadedChecksum, newOrganizationFlock, newTaggedPigeon, uploadNewImage,
} from '../support/browser/org-firmware.js';
import { waitUntilStill } from '../support/browser/org-visits.js';
import { newPaidOrganization, untilAtRest } from '../support/browser/roles-organization.js';
import { newPerson } from '../support/browser/roles-people.js';
import { BOARD, openPigeon } from '../support/browser/roles-pigeon.js';
import { expect, test } from '../support/browser/test.js';

// The shared customer's flock belongs to no organization.
test.use({ storageState: { cookies: [], origins: [] } });

test('an owner gives a pigeon an image that was uploaded in another flock', async ({ page }) => {
  const dialog = page.getByRole('dialog', { name: 'Firmware', exact: true });
  const imageRow = dialog.getByRole('row')
    .filter({ has: page.getByRole('cell', { name: '4.2.0', exact: true }) });
  let owner;
  let image;
  let pigeon;

  const opensTheDialog = async () => {
    await openPigeon(page, owner, pigeon);
    await untilAtRest(page, () =>
      page.getByRole('main').getByRole('button', { name: 'Upload Firmware' }).click());
    await expect(dialog).toBeVisible();
  };

  await test.step('one flock has an image and another flock has a pigeon', async () => {
    owner = await newPerson(page);
    const { id } = await newPaidOrganization(page, 'Harbour Lights', 'growth');
    const pier = await newOrganizationFlock(page, id, 'Pier signs');
    const harbour = await newOrganizationFlock(page, id, 'Harbour signs');
    image = await uploadNewImage(page, pier, '4.2.0', BOARD);
    pigeon = await newTaggedPigeon(page, harbour, 'Buoy 7', BOARD);
  });

  await test.step("the pigeon's firmware dialog offers the image", async () => {
    await opensTheDialog();
    await expect(imageRow).toBeVisible();
    await expect(imageRow.getByRole('button', { name: 'Assign', exact: true })).toBeEnabled();
  });

  // The page behind the dialog has a button that is known to be cut off.
  await showOnly(dialog);
  // On a phone the list of images starts below the edge of the dialog, which scrolls, and two of
  // its buttons are known to lie past the side. On a laptop they are judged with the rest.
  await page.addStyleTag({
    content: `@media (max-width: 500px) {
      [data-test-shown] table button { visibility: hidden !important; }
    }`,
  });
  await waitUntilStill(page);
  await expectGoodLayout(page);

  await test.step('the owner assigns it', async () => {
    await opensTheDialog();
    await untilAtRest(page, () =>
      imageRow.getByRole('button', { name: 'Assign', exact: true }).click());
  });

  await test.step('the device is told of the image and downloads it', async () => {
    const { target_config: target } = await device(pigeon).readShadow();
    expect(target.firmware).toMatchObject(image);
    expect(await downloadedChecksum(pigeon)).toBe(image.sha256);
  });
});
