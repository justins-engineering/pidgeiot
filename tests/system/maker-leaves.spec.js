import { readAs } from '../support/browser/access-card.js';
import { createFlock, createPigeon } from '../support/browser/customer.js';
import { copiedEndpoint, device } from '../support/browser/device.js';
import { mailedInvitation, reportReading, statusFor } from '../support/browser/maker-visits.js';
import { transferFlock } from '../support/browser/organization.js';
import {
  acceptTerms, newCustomer, openPage, sendPassword, signOut, signUpAndVerify,
} from '../support/browser/signin-customer.js';
import { createPaidOrganization } from '../support/browser/signin-invite.js';
import { expect, test } from '../support/browser/test.js';

// The path is the one /documentation/ describes under "One organization per customer".
test("a maker sets up a customer's devices and leaves", async ({ page }) => {
  // The end of the maker's access alone may take the 75 seconds that docs/api.md gives it.
  test.setTimeout(240_000);

  const main = page.getByRole('main');
  const customer = newCustomer();
  const maker = newCustomer();
  // One is registered before the flock moves into the organization, the other after.
  const signs = [
    { name: 'Pier 4 sign', reading: '21.5' },
    { name: 'Pier 5 sign', reading: '19.5' },
  ];
  let organizationPage;
  let flockPage;

  const signInAgain = async (person) => {
    await openPage(page, '/login');
    await sendPassword(page, person);
    await expect(page.getByRole('button', { name: 'User menu' })).toBeVisible();
  };
  const registerSign = async (sign) => {
    const { id, token } = await createPigeon(page, sign.name);
    Object.assign(sign, { id, token, endpoint: await copiedEndpoint(page), page: page.url() });
  };
  const showsTheSignAndItsReading = async ({ name, reading, page: address }) => {
    await openPage(page, address);
    await expect(main.getByRole('heading', { name, exact: true })).toBeVisible();
    const readings = main.locator('section')
      .filter({ has: page.getByRole('heading', { name: 'Latest readings' }) });
    await expect(readings.getByText('temp_c', { exact: true })).toBeVisible();
    await expect(readings.getByText(reading, { exact: true })).toBeVisible();
  };

  await test.step('the customer signs up, creates their organization and pays', async () => {
    await signUpAndVerify(page, customer);
    await sendPassword(page, customer);
    await acceptTerms(page);
    await createPaidOrganization(page, 'Harbour Lights');
    organizationPage = page.url();
  });

  await test.step('the customer invites the maker as an admin', async () => {
    await page.getByPlaceholder('teammate@example.com').fill(maker.email);
    await main.locator('form').filter({ has: page.getByPlaceholder('teammate@example.com') })
      .getByRole('combobox').selectOption({ label: 'admin' });
    await main.getByRole('button', { name: 'Send invite' }).click();
    await page.getByRole('button', { name: 'Done' }).click();
    await signOut(page);
  });

  await test.step('the maker signs up and accepts the invitation in their mail', async () => {
    await signUpAndVerify(page, maker);
    await sendPassword(page, maker);
    await acceptTerms(page);
    await expect(main.getByRole('heading', { name: 'Welcome to PidgeIoT' })).toBeVisible();
    await openPage(page, await mailedInvitation(maker.email));
    await main.getByRole('button', { name: 'Accept invitation' }).click();
    await expect(main.getByText('Welcome to Harbour Lights.')).toBeVisible();
  });

  await test.step('the maker creates a flock and registers a device in it', async () => {
    await page.getByRole('link', { name: 'Dashboard', exact: true }).click();
    await createFlock(page, 'Pier signs');
    flockPage = page.url();
    await registerSign(signs[0]);
  });

  await test.step('the maker moves the flock into the organization', async () => {
    await openPage(page, flockPage);
    await transferFlock(page, 'Harbour Lights');
  });

  await test.step("the maker registers a second device in the organization's flock", async () => {
    await registerSign(signs[1]);
  });

  await test.step('each device reports, and the maker sees its reading', async () => {
    for (const sign of signs) {
      const { target_version: version } = await device(sign).readShadow();
      await device(sign).reportShadow({ brightness: 40 }, version);
      await reportReading(sign, { temp_c: sign.reading });
      // The backend may take a reading before it has stored it.
      await expect
        .poll(async () => (await readAs(page, `/pigeons/${sign.id}/telemetry`))
          .map(({ key, value }) => [key, value]))
        .toEqual([['temp_c', sign.reading]]);
      await showsTheSignAndItsReading(sign);
    }
    await signOut(page);
  });

  await test.step('the customer removes the maker from the organization', async () => {
    await signInAgain(customer);
    await openPage(page, organizationPage);
    await main.getByRole('row').filter({ hasText: maker.email })
      .getByRole('button', { name: 'Remove' }).click();
    await page.getByRole('button', { name: 'Remove Member' }).click();
    await expect(main.getByRole('heading', { name: 'Members (1)' })).toBeVisible();
    await expect(main.getByRole('row').filter({ hasText: maker.email })).toHaveCount(0);
    await signOut(page);
  });

  await test.step("the maker is refused both devices' pages", async () => {
    await signInAgain(maker);
    for (const { id, name, page: address } of signs) {
      await expect
        .poll(() => statusFor(page, `/pigeons/${id}`), {
          message: "the maker's access has ended", timeout: 90_000, intervals: [1_000],
        })
        .toBe(403);
      // The page looks the same while it waits and once it was refused, so its answer is read.
      const answer = page.waitForResponse((reply) =>
        new URL(reply.url()).pathname === `/pigeons/${id}/detail`);
      await openPage(page, address);
      expect((await answer).status(), 'the answer the page got').toBe(403);
      await page.waitForLoadState('networkidle');
      await expect(main.getByText(name)).toHaveCount(0);
      await expect(main.getByText('Latest readings')).toHaveCount(0);
    }
  });

  await test.step('the maker no longer has the flock', async () => {
    await openPage(page, '/flocks');
    await expect(main.getByRole('heading', { name: 'No flocks yet' })).toBeVisible();
    await expect(main.getByText('Pier signs')).toHaveCount(0);
    await signOut(page);
  });

  await test.step('the customer still sees both devices and their readings', async () => {
    await signInAgain(customer);
    await openPage(page, flockPage);
    await expect(main.getByText('Pigeons (2)', { exact: true })).toBeVisible();
    for (const sign of signs) await showsTheSignAndItsReading(sign);
  });

  await test.step('each device still reads its shadow with the same token', async () => {
    for (const sign of signs) {
      const shadow = await device(sign).readShadow();
      expect(shadow.current_config).toEqual({ brightness: 40 });
    }
  });
});
