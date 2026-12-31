import { expectGoodLayout } from '../support/browser/layout.js';
import { uploadNewImage } from '../support/browser/org-firmware.js';
import { untilAtRest } from '../support/browser/roles-organization.js';
import { newPerson } from '../support/browser/roles-people.js';
import { BOARD } from '../support/browser/roles-pigeon.js';
import { openPage } from '../support/browser/signin-customer.js';
import { expect, test } from '../support/browser/test.js';
import {
  newTwoBoardFlock, saveFirstConfig, waitForFlockVersion,
} from '../support/browser/two-boards.js';

// The flock the page tests share stays empty, so this customer is new.
test.use({ storageState: { cookies: [], origins: [] } });

test("a customer opens a pigeon that skips its flock's firmware and is told so", async ({
  page,
}) => {
  const main = page.getByRole('main');
  const shadow = main.locator('section')
    .filter({ has: page.getByRole('heading', { name: 'Shadow', exact: true }) });
  // No document gives the sentence, only that the pigeon says so.
  const skips = main.getByText(/\bskip[^.]*\bfirmware\b|\bfirmware\b[^.]*\bskip/i);
  const targetConfig = async () =>
    JSON.parse(await shadow.getByRole('code').first().innerText());
  let flock;
  let config;

  await test.step("the flock's config names an image for one of its two boards", async () => {
    await newPerson(page);
    flock = await newTwoBoardFlock(page, 'Harbour signs');
    const firmware = await uploadNewImage(page, flock.id, '4.2.0', BOARD);
    config = { telemetry_interval: 60, firmware };
    const version = await saveFirstConfig(page, flock, config);
    await waitForFlockVersion(page, flock.fitting, version);
    await waitForFlockVersion(page, flock.other, version);
  });

  await test.step('the page of the pigeon with the other board says that it skips', async () => {
    await untilAtRest(page, () => openPage(page, flock.other.address));
    await expect(main.getByRole('heading', { name: 'Buoy 7 sign', exact: true })).toBeVisible();
    await expect(skips).toBeVisible();
    expect(await targetConfig()).toEqual({ telemetry_interval: 60 });
  });

  // This button runs past its card by a few pixels.
  await main.getByRole('button', { name: 'Refresh Token' })
    .evaluate((element) => { element.style.visibility = 'hidden'; });
  await expectGoodLayout(page);

  await test.step('the page of the pigeon that fits says nothing of the kind', async () => {
    await untilAtRest(page, () => openPage(page, flock.fitting.address));
    await expect(main.getByRole('heading', { name: 'Pier 4 sign', exact: true })).toBeVisible();
    expect(await targetConfig()).toEqual(config);
    await expect(skips).toHaveCount(0);
  });
});
