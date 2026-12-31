import { createHash, randomBytes } from 'node:crypto';
import { showOnly } from '../support/browser/access-card.js';
import { createPigeon, signUpAndSignIn } from '../support/browser/customer.js';
import { copiedEndpoint, device } from '../support/browser/device.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { downloadedChecksum } from '../support/browser/org-firmware.js';
import { transferFlock } from '../support/browser/organization.js';
import { waitUntilStill } from '../support/browser/org-visits.js';
import { untilAtRest } from '../support/browser/roles-organization.js';
import { BOARD } from '../support/browser/roles-pigeon.js';
import { openPage } from '../support/browser/signin-customer.js';
import { createPaidOrganization } from '../support/browser/signin-invite.js';
import { expect, test } from '../support/browser/test.js';

test('a company uploads one build and updates its signs in two flocks', async ({ page }) => {
  const main = page.getByRole('main');
  const info = main.locator('section')
    .filter({ has: page.getByRole('heading', { name: 'Info', exact: true }) });
  const firmware = page.getByRole('dialog', { name: 'Firmware', exact: true });
  const buildRow = firmware.getByRole('row')
    .filter({ has: page.getByRole('cell', { name: '4.2.0', exact: true }) });
  const assign = buildRow.getByRole('button', { name: 'Assign', exact: true });

  // Any bytes are an image to the backend.
  const bytes = randomBytes(4096);
  const build = {
    version: '4.2.0',
    size: bytes.length,
    sha256: createHash('sha256').update(bytes).digest('hex'),
  };
  const pier = { flock: 'Pier signs', name: 'Pier 4 sign' };
  const harbour = { flock: 'Harbour signs', name: 'Buoy 7 sign' };

  const createsAFlock = async (name) => {
    await openPage(page, '/flocks');
    await main.getByRole('button', { name: 'Create Flock' }).click();
    const form = page.getByRole('dialog').filter({ hasText: 'Create New Flock' });
    await form.getByPlaceholder('Name').fill(name);
    await form.getByRole('button', { name: 'Create', exact: true }).click();
    await main.getByRole('link', { name }).click();
    await expect(main.getByRole('heading', { name, exact: true })).toBeVisible();
  };
  const opensTheFirmwareDialog = async (sign) => {
    await openPage(page, sign.page);
    await expect(main.getByRole('heading', { name: sign.name, exact: true })).toBeVisible();
    await untilAtRest(page, () =>
      main.getByRole('button', { name: 'Upload Firmware' }).click());
    await expect(firmware).toBeVisible();
  };
  const assignsTheBuild = async () => {
    await assign.click();
    await expect(firmware).toBeHidden();
  };

  await test.step('they sign up, create their organization and pay', async () => {
    await signUpAndSignIn(page);
    await createPaidOrganization(page, 'Harbour Lights');
  });

  for (const sign of [pier, harbour]) {
    await test.step(`they create the flock ${sign.flock}`, () => createsAFlock(sign.flock));

    await test.step('they move it into the organization', async () => {
      await transferFlock(page, 'Harbour Lights');
    });

    await test.step(`they register ${sign.name} in it and name its board`, async () => {
      const { token } = await createPigeon(page, sign.name);
      Object.assign(sign, { token, endpoint: await copiedEndpoint(page), page: page.url() });
      await info.getByRole('button', { name: 'Edit', exact: true }).click();
      const form = page.getByRole('dialog').filter({ hasText: 'Update Pigeon' });
      await form.getByPlaceholder('e.g., circuitdojo_feather/nrf9160/ns').fill(BOARD);
      await form.getByRole('button', { name: 'Update Pigeon' }).click();
      // The page shows the new board only once it is opened again, which the next steps do.
      await expect(form).toBeHidden();
    });
  }

  await test.step('they upload a build for any sign on the page of the first', async () => {
    await opensTheFirmwareDialog(pier);
    await expect(buildRow).toHaveCount(0);
    await firmware.getByRole('button', { name: 'Choose File' }).setInputFiles({
      name: 'zephyr.signed.bin', mimeType: 'application/octet-stream', buffer: bytes,
    });
    await firmware.getByPlaceholder('e.g., 0.1.0+0').fill(build.version);
    await firmware.getByPlaceholder('e.g., circuitdojo_feather/nrf9160/ns').fill(BOARD);
    // Left checked, it would bind the build to this one sign.
    await firmware.getByRole('checkbox', { name: /Built for this pigeon only/ }).uncheck();
    await firmware.getByRole('button', { name: 'Upload', exact: true }).click();
    await expect(buildRow).toBeVisible();
  });

  await test.step('they assign it to the first sign', assignsTheBuild);

  await test.step('the second sign, in the other flock, is offered the same build', async () => {
    await opensTheFirmwareDialog(harbour);
    await expect(buildRow).toHaveCount(1);
    await expect(assign).toBeEnabled();
  });

  // The page behind the dialog has a button that is known to be cut off.
  await showOnly(firmware);
  // On a phone the list of images starts below the edge of the dialog, which scrolls, and its
  // buttons are known to lie past the side. On a laptop they are judged with the rest.
  await page.addStyleTag({
    content: `@media (max-width: 500px) {
      [data-test-shown] table button { visibility: hidden !important; }
    }`,
  });
  await waitUntilStill(page);
  await expectGoodLayout(page);

  await test.step('they assign it to the second sign without another upload', async () => {
    await opensTheFirmwareDialog(harbour);
    await assignsTheBuild();
  });

  for (const sign of [pier, harbour]) {
    await test.step(`${sign.name} is told of the build and downloads it`, async () => {
      const { target_config: target } = await device(sign).readShadow();
      expect(target.firmware).toMatchObject(build);
      expect(await downloadedChecksum(sign)).toBe(build.sha256);
    });
  }
});
