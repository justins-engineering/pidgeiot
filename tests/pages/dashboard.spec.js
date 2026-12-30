import { createFlock, createPigeon, signUpAndSignIn } from '../support/browser/customer.js';
import { copiedEndpoint, device } from '../support/browser/device.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { openPage } from '../support/browser/org-visits.js';
import { expect, test } from '../support/browser/test.js';

// The page counts everything the customer owns, so this customer is the test's own.
test.use({ storageState: { cookies: [], origins: [] } });

test('a customer sees the state of their whole fleet on the overview', async ({ page }) => {
  const main = page.getByRole('main');
  let flockAddress;

  await test.step('they sign up and are asked to create a first flock', async () => {
    await signUpAndSignIn(page);
    await expect(main.getByRole('link', { name: 'Create a Flock' })).toBeVisible();
  });
  await expectGoodLayout(page);

  await test.step('they create a flock with three pigeons', async () => {
    await createFlock(page, 'Pier signs');
    flockAddress = page.url();
    await createPigeon(page, 'Pier 1 sign');
    await openPage(page, flockAddress);
    await createPigeon(page, 'Pier 2 sign');
    await openPage(page, flockAddress);
  });

  await test.step('the third one reports', async () => {
    const { token } = await createPigeon(page, 'Pier 3 sign');
    const sign = device({ endpoint: await copiedEndpoint(page), token });
    const { target_version: version } = await sign.readShadow();
    await sign.reportShadow({ brightness: 40 }, version);
  });

  await test.step('they open the overview', async () => {
    await page.goto('/dashboard');
    await expect(main.getByRole('heading', { name: 'Fleet Overview' })).toBeVisible();
  });

  await test.step('it counts one flock, three pigeons and the one that is online', async () => {
    await expect(main).toMatchAriaSnapshot(`
      - text: Flocks 1 Groups you own
      - text: Pigeons 3 Registered devices
      - text: Online 1 Seen within cadence
      - text: Needs Attention 0 Stale or offline
    `);
    await expect(main).toMatchAriaSnapshot(`
      - heading "Fleet Health" [level=2]
      - text: Online 1 Stale 0 Offline 0 Unknown 2
    `);
  });

  await test.step('it shows each pigeon with its flock and its state', async () => {
    await expect(main).toMatchAriaSnapshot(`
      - text: /Pier 1 sign Unknown HTTPS Pier signs Never seen/
    `);
    await expect(main).toMatchAriaSnapshot(`
      - text: /Pier 2 sign Unknown HTTPS Pier signs Never seen/
    `);
    await expect(main).toMatchAriaSnapshot(`
      - text: /Pier 3 sign Online HTTPS Pier signs/
    `);
  });

  await test.step('no alert is firing', async () => {
    await expect(main.getByText('No flock-level alerts are firing right now.')).toBeVisible();
  });
  await expectGoodLayout(page);

  await test.step('they open the flock from its card', async () => {
    await main.getByRole('link', { name: 'Pier signs 3 pigeons 1 online' }).click();
    await expect(main.getByRole('heading', { name: 'Pier signs', exact: true })).toBeVisible();
    expect(page.url()).toBe(flockAddress);
  });
});
