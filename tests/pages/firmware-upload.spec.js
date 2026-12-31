import { createHash, randomBytes } from 'node:crypto';
import { truncate, writeFile } from 'node:fs/promises';
import { createFlock, createPigeon, signUpAndSignIn } from '../support/browser/customer.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { openPage } from '../support/browser/org-visits.js';
import { expect, test } from '../support/browser/test.js';

// The upload form is on a pigeon's page, and the flock the page tests share holds no pigeon.
test.use({ storageState: { cookies: [], origins: [] } });

test.beforeEach("a customer of the test's own has a pigeon", async ({ page }) => {
  await signUpAndSignIn(page);
  await createFlock(page, 'Pier signs');
  await createPigeon(page, 'Pier 4 sign');
});

function firmwareDialog(page) {
  return page.getByRole('dialog', { name: 'Firmware', exact: true });
}

/** Opens the pigeon's firmware afresh and returns the images the backend lists for it. */
async function openFirmware(page) {
  await openPage(page, page.url());
  const answer = page.waitForResponse((response) =>
    response.request().method() === 'GET' &&
    /^\/pigeons\/[0-9a-f]+\/firmware$/.test(new URL(response.url()).pathname));
  await page.getByRole('button', { name: 'Upload Firmware' }).click();
  await expect(firmwareDialog(page)).toBeVisible();
  return (await answer).json();
}

async function describeImage(page, { version, board }) {
  const firmware = firmwareDialog(page);
  await firmware.getByPlaceholder('e.g., 0.1.0+0').fill(version);
  await firmware.getByPlaceholder('e.g., circuitdojo_feather/nrf9160/ns').fill(board);
}

async function chooseFile(page, path) {
  const chooser = page.waitForEvent('filechooser');
  await firmwareDialog(page).getByRole('button', { name: 'Choose File' }).click();
  await (await chooser).setFiles(path);
}

test('a customer uploads a 3 MB firmware image and finds it in the list', async ({
  page,
}, testInfo) => {
  const firmware = firmwareDialog(page);
  const upload = firmware.getByRole('button', { name: 'Upload', exact: true });
  const listed = firmware.getByRole('row', { name: /^2\.4\.0 .*porch_light\/nrf9160\/ns/ });
  const image = randomBytes(3_000_000);
  const path = testInfo.outputPath('pier-sign.bin');
  await writeFile(path, image);

  await test.step('they open the firmware of their pigeon, which has none', async () => {
    expect(await openFirmware(page)).toEqual([]);
  });

  await test.step('they choose the image and give its version and board', async () => {
    await describeImage(page, { version: '2.4.0', board: 'porch_light/nrf9160/ns' });
    await chooseFile(page, path);
    await expect(upload, 'the button that uploads the 3 MB image').toBeEnabled();
  });
  await expectGoodLayout(page, firmware);

  await test.step('they upload it and see it in the list with its version', async () => {
    await upload.click();
    await expect(listed).toBeVisible();
  });

  await test.step('after a reload the whole image is there', async () => {
    expect(await openFirmware(page)).toEqual([expect.objectContaining({
      version: '2.4.0',
      board: 'porch_light/nrf9160/ns',
      size: 3_000_000,
      sha256: createHash('sha256').update(image).digest('hex'),
    })]);
    await expect(listed).toBeVisible();
  });
});

test('a customer is told that an image over 100 MB is too large, and nothing is sent', async ({
  page,
}, testInfo) => {
  const firmware = firmwareDialog(page);
  const path = testInfo.outputPath('harbour-gateway.bin');
  // Holes, so that it takes no room on the disk.
  await writeFile(path, '');
  await truncate(path, 100_000_001);

  const sent = [];
  page.on('request', (request) => {
    const { pathname } = new URL(request.url());
    if (request.method() !== 'GET' && pathname.endsWith('/firmware')) sent.push(pathname);
  });

  await test.step('they open the firmware and give a version and a board', async () => {
    await openFirmware(page);
    await describeImage(page, { version: '2.4.0', board: 'porch_light/nrf9160/ns' });
  });

  await test.step('they choose an image one byte over 100 MB and are told the limit', async () => {
    // Only the lines that appear count, since the form may name its limit from the start.
    const before = (await firmware.innerText()).split('\n');
    const told = async () => (await firmware.innerText()).split('\n')
      .filter((line) => !before.includes(line)).join(' ');
    await chooseFile(page, path);
    await expect.poll(told, 'the message names the limit').toMatch(/\b100\s?MB/i);
    await expect.poll(told, 'the message says the image is too large')
      .toMatch(/too (large|big)|larger|bigger|over|exceed|limit|more than|at most|maximum/i);
  });
  await expectGoodLayout(page, firmware);

  await test.step('they cannot upload it, and nothing was sent or listed', async () => {
    await expect(firmware.getByRole('button', { name: 'Upload', exact: true })).toBeDisabled();
    expect(await openFirmware(page)).toEqual([]);
    expect(sent, 'requests to the upload route').toEqual([]);
  });
});
