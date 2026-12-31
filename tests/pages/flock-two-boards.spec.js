import { device } from '../support/browser/device.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { uploadNewImage } from '../support/browser/org-firmware.js';
import { untilAtRest } from '../support/browser/roles-organization.js';
import { newPerson } from '../support/browser/roles-people.js';
import { BOARD } from '../support/browser/roles-pigeon.js';
import { openPage } from '../support/browser/signin-customer.js';
import { expect, test } from '../support/browser/test.js';
import {
  labelOf, newTwoBoardFlock, waitForFlockVersion,
} from '../support/browser/two-boards.js';

// The flock the page tests share stays empty, so each customer here is new.
test.use({ storageState: { cookies: [], origins: [] } });

const viewLinks = (page) => page.getByRole('main').getByRole('table')
  .getByRole('link', { name: /^View/ });

test('a customer saves firmware for a flock with two boards and is told who skips it', async ({
  page,
}) => {
  // The whole page is a section around the card's, so the innermost one is taken.
  const card = page.getByRole('main').locator('section')
    .filter({ has: page.getByRole('heading', { name: 'Config', exact: true }) }).last();
  // No document gives the sentence, only that the number and the skipping are told.
  const twoSkip = card.getByText(/\bskip[^.]*\b2\b|\b2\b[^.]*\bskip/i);
  let flock;
  let config;

  await test.step('one of three pigeons has the board of the uploaded image', async () => {
    await newPerson(page);
    flock = await newTwoBoardFlock(page, 'Harbour signs');
    const firmware = await uploadNewImage(page, flock.id, '4.2.0', BOARD);
    config = { telemetry_interval: 60, firmware };
  });

  await test.step("they open the flock's config and put the image in", async () => {
    await untilAtRest(page, () => openPage(page, flock.address));
    await expect(twoSkip).toHaveCount(0);
    await card.getByRole('button', { name: 'Edit', exact: true }).click();
    const editor = page.getByRole('dialog', { name: 'Flock config' });
    await editor.getByRole('textbox').fill(JSON.stringify(config));
    await untilAtRest(page, () =>
      editor.getByRole('button', { name: 'Save and send' }).click());
  });

  await test.step('the card says that 2 skip the firmware, and shows the config', async () => {
    await expect(twoSkip).toBeVisible();
    await expect(twoSkip).toContainText(/firmware/i);
    expect(JSON.parse(await card.getByRole('code').innerText())).toEqual(config);
  });

  await test.step('the device with the board is told of the image', async () => {
    await waitForFlockVersion(page, flock.fitting, 1);
    expect((await device(flock.fitting).readShadow()).target_config).toEqual(config);
  });

  // On a phone these links lie outside their card.
  await viewLinks(page).evaluateAll((links) => {
    for (const link of links) link.style.visibility = 'hidden';
  });
  await expect(twoSkip).toBeVisible();
  await expectGoodLayout(page);
});

test('a customer opens a pigeon from the list on a phone', async ({ page }) => {
  let flock;

  await test.step('their flock has three pigeons', async () => {
    await newPerson(page);
    flock = await newTwoBoardFlock(page, 'Harbour signs');
  });

  await test.step('they open the flock on a phone', async () => {
    await page.setViewportSize({ width: 390, height: 844 });
    await untilAtRest(page, () => openPage(page, flock.address));
    await expect(viewLinks(page)).toHaveCount(3);
  });

  // The whole layout check would also report that these links lie outside their card.
  await test.step('each "View" stands on one line and is not cut off', async () => {
    for (const link of await viewLinks(page).all()) {
      expect(await labelOf(link)).toEqual({ lines: 1, cutOff: false });
    }
  });

  await test.step('they scroll to the "View" of a pigeon and its page opens', async () => {
    const view = page.getByRole('row').filter({ hasText: 'Buoy 7 sign' })
      .getByRole('link', { name: /^View/ });
    await view.scrollIntoViewIfNeeded();
    await view.click();
    await expect(page).toHaveURL(new RegExp(`${flock.other.address}/?$`));
    await expect(page.getByRole('main').getByRole('heading', { name: 'Buoy 7 sign', exact: true }))
      .toBeVisible();
  });
});
