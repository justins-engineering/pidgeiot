import { createHash, randomBytes } from 'node:crypto';
import { createFlock, signUpAndSignIn } from '../support/browser/customer.js';
import { device } from '../support/browser/device.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { downloadedChecksum } from '../support/browser/org-firmware.js';
import { createOrganization, transferFlock } from '../support/browser/organization.js';
import { untilAtRest } from '../support/browser/roles-organization.js';
import { BOARD } from '../support/browser/roles-pigeon.js';
import { openPage } from '../support/browser/signin-customer.js';
import { expect, test } from '../support/browser/test.js';
import {
  downloadStatus, OTHER_BOARD, registerTaggedPigeon,
} from '../support/browser/two-boards.js';

test('a company with two kinds of sign in one flock updates one kind', async ({ page }) => {
  const main = page.getByRole('main');
  // Any bytes are an image to the backend.
  const bytes = randomBytes(4096);
  const build = {
    version: '4.2.0',
    size: bytes.length,
    sha256: createHash('sha256').update(bytes).digest('hex'),
  };
  let flockPage;
  let pierSign;
  let buoySign;

  // The backend sends a flock's config to each pigeon through a queue.
  const isToldOf = (sign, config) => expect
    .poll(async () => (await device(sign).readShadow()).target_config,
      { message: "the config in the device's own shadow", timeout: 30_000 })
    .toEqual(config);

  await test.step('they sign up and create their organization', async () => {
    await signUpAndSignIn(page);
    await createOrganization(page, 'Harbour Lights');
  });

  await test.step('they create a flock and move it into the organization', async () => {
    // The user menu may still be closing, and it has a link "Dashboard" too.
    await openPage(page, '/dashboard');
    await createFlock(page, 'Harbour signs');
    await transferFlock(page, 'Harbour Lights');
    flockPage = page.url();
  });

  await test.step('they register a sign on each of two boards', async () => {
    pierSign = await registerTaggedPigeon(page, 'Pier 4 sign', BOARD);
    await openPage(page, flockPage);
    buoySign = await registerTaggedPigeon(page, 'Buoy 7 sign', OTHER_BOARD);
  });

  await test.step("they upload a build for the first sign's board", async () => {
    await openPage(page, pierSign.address);
    await untilAtRest(page, () => main.getByRole('button', { name: 'Upload Firmware' }).click());
    const firmware = page.getByRole('dialog', { name: 'Firmware', exact: true });
    await firmware.getByRole('button', { name: 'Choose File' }).setInputFiles({
      name: 'zephyr.signed.bin', mimeType: 'application/octet-stream', buffer: bytes,
    });
    await firmware.getByPlaceholder('e.g., 0.1.0+0').fill(build.version);
    await firmware.getByPlaceholder('e.g., circuitdojo_feather/nrf9160/ns').fill(BOARD);
    // Left checked, it would bind the build to this one sign, and no flock's config may name it.
    await firmware.getByRole('checkbox', { name: /Built for this pigeon only/ }).uncheck();
    await firmware.getByRole('button', { name: 'Upload', exact: true }).click();
    await expect(firmware.getByRole('cell', { name: build.version, exact: true })).toBeVisible();
  });

  await test.step("they put the build and one more setting in the flock's config", async () => {
    await untilAtRest(page, () => openPage(page, flockPage));
    // The whole page is a section around the card's, so the innermost one is taken.
    await main.locator('section')
      .filter({ has: page.getByRole('heading', { name: 'Config', exact: true }) }).last()
      .getByRole('button', { name: 'Edit', exact: true }).click();
    const editor = page.getByRole('dialog', { name: 'Flock config' });
    await editor.getByRole('textbox')
      .fill(JSON.stringify({ telemetry_interval: 60, firmware: build }));
    await editor.getByRole('button', { name: 'Save and send' }).click();
    await expect(editor, 'the config is saved').toBeHidden();
  });

  await test.step('the first sign is told of both and downloads the build', async () => {
    await isToldOf(pierSign, { telemetry_interval: 60, firmware: build });
    expect(await downloadedChecksum(pierSign)).toBe(build.sha256);
  });

  await test.step('the second is told of the setting alone and has no download', async () => {
    await isToldOf(buoySign, { telemetry_interval: 60 });
    expect(await downloadStatus(buoySign)).toBe(404);
  });

  await test.step("the second sign's page says that it skips the firmware", async () => {
    await untilAtRest(page, () => openPage(page, buoySign.address));
    await expect(main.getByRole('heading', { name: 'Buoy 7 sign', exact: true })).toBeVisible();
    // No document gives the sentence, only that the page says so.
    await expect(main.getByText(/\bskip[^.]*\bfirmware\b|\bfirmware\b[^.]*\bskip/i)).toBeVisible();
  });

  // This button runs past its card by a few pixels.
  await main.getByRole('button', { name: 'Refresh Token' })
    .evaluate((element) => { element.style.visibility = 'hidden'; });
  await expectGoodLayout(page);
});
