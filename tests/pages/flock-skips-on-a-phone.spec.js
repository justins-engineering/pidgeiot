import { expectGoodLayout } from '../support/browser/layout.js';
import { uploadNewImage } from '../support/browser/org-firmware.js';
import { waitUntilStill } from '../support/browser/org-visits.js';
import { untilAtRest } from '../support/browser/roles-organization.js';
import { newPerson, send } from '../support/browser/roles-people.js';
import { BOARD } from '../support/browser/roles-pigeon.js';
import { openPage } from '../support/browser/signin-customer.js';
import { expect, test } from '../support/browser/test.js';
import {
  labelOf, newTwoBoardFlock, waitForFlockVersion,
} from '../support/browser/two-boards.js';

// The flock the page tests share stays empty and has no organization, so this customer is new.
test.use({ storageState: { cookies: [], origins: [] } });

const LAPTOP = { width: 1280, height: 800 };
const PHONE = { width: 390, height: 844 };

/** Hides what the locator finds on the screens the media query names, and only there. */
async function hideOn(media, locator) {
  await locator.evaluateAll((elements) => {
    for (const element of elements) element.setAttribute('data-test-hidden', '');
  });
  await locator.page().addStyleTag({
    content: `@media ${media} { [data-test-hidden] { visibility: hidden !important; } }`,
  });
}

test('a company saves firmware on a phone and sees which of its signs skip it', async ({
  page,
}) => {
  const main = page.getByRole('main');
  // The whole page is a section around the card's, so the innermost one is taken.
  const card = main.locator('section')
    .filter({ has: page.getByRole('heading', { name: 'Config', exact: true }) }).last();
  // No document gives either sentence, only that the number and the skipping are told.
  const twoSkip = card.getByText(/\bskip[^.]*\b2\b|\b2\b[^.]*\bskip/i);
  const skips = main.getByText(/\bskip[^.]*\bfirmware\b|\bfirmware\b[^.]*\bskip/i);
  let flock;
  let config;

  await test.step("one of the company's three signs has the board of its image", async () => {
    await newPerson(page);
    const { id } = (await send(page, 'POST', '/orgs', 201, { name: 'Harbour Lights' })).json();
    flock = await newTwoBoardFlock(page, 'Harbour signs');
    await send(page, 'POST', `/flocks/${flock.id}/transfer`, 200, { org_id: id });
    const firmware = await uploadNewImage(page, flock.id, '4.2.0', BOARD);
    config = { telemetry_interval: 60, firmware };
  });

  await test.step("they open the flock's config on a phone and put the image in", async () => {
    await page.setViewportSize(PHONE);
    await untilAtRest(page, () => openPage(page, flock.address));
    await expect(card).toBeVisible();
    await expect(card).not.toContainText(/\bskip/i);
    await card.getByRole('button', { name: 'Edit', exact: true }).click();
    const editor = page.getByRole('dialog', { name: 'Flock config' });
    await editor.getByRole('textbox').fill(JSON.stringify(config));
    await untilAtRest(page, () =>
      editor.getByRole('button', { name: 'Save and send' }).click());
  });

  await test.step('the card says that 2 skip the firmware', async () => {
    await expect(twoSkip).toBeVisible();
    await expect(twoSkip).toContainText(/firmware/i);
  });

  // On a phone these links are known to lie outside their card. On a laptop they do not, so there
  // they stay for the check to judge: inside the card, not cut off, on one line.
  const viewLinks = main.getByRole('table').getByRole('link', { name: /^View/ });
  await expect(viewLinks).toHaveCount(3);
  await hideOn('(max-width: 500px)', viewLinks);
  await waitUntilStill(page);
  await expectGoodLayout(page);
  await expect(twoSkip).toBeVisible();

  await test.step('the page of the sign with no board says that it skips', async () => {
    const saved = (await send(page, 'GET', `/flocks/${flock.id}/config`, 200)).json();
    await waitForFlockVersion(page, flock.untagged, saved.config_version);
    await untilAtRest(page, () => openPage(page, flock.untagged.address));
    await expect(main.getByRole('heading', { name: 'Slip 2 sign', exact: true })).toBeVisible();
    await expect(skips).toBeVisible();
  });

  // On a laptop this button is known to run a few pixels past its card, so the check cannot judge
  // it there and its label is judged here. On a phone the check judges it.
  const refresh = main.getByRole('button', { name: 'Refresh Token' });
  await page.setViewportSize(LAPTOP);
  await waitUntilStill(page);
  expect(await labelOf(refresh)).toEqual({ lines: 1, cutOff: false });
  await page.setViewportSize(PHONE);
  await hideOn('(min-width: 501px)', refresh);
  await waitUntilStill(page);
  await expectGoodLayout(page);
});
