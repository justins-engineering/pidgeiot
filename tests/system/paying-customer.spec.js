import { createFlock, createPigeon, signUpAndSignIn } from '../support/browser/customer.js';
import { copiedEndpoint, device } from '../support/browser/device.js';
import { createOrganization, transferFlock } from '../support/browser/organization.js';
import { payCheckout, priceIds, readCheckout, sendWebhook } from '../support/browser/stripe.js';
import { expect, test } from '../support/browser/test.js';

// The Stripe lookup keys of the three prices docs/api.md lists for a checkout. It gives no key for
// the plan's own price, which goes by the plan's name.
const BUILDER_PRICES = ['builder', 'message-overage', 'device-overage-builder'];

test('a customer signs up, pays for Builder and runs a device from the dashboard', async ({
  page,
}) => {
  const main = page.getByRole('main');
  const shadowCard = main.locator('section')
    .filter({ has: page.getByRole('heading', { name: 'Shadow', exact: true }) });
  let checkout;
  let sign;
  let firstRead;
  let newTarget;

  await test.step('they sign up, verify their address, sign in and accept the terms', async () => {
    await signUpAndSignIn(page);
  });

  await test.step('they create the organization that will pay, on the free plan', async () => {
    await createOrganization(page, 'Harbour Lights');
    await expect(main.getByText('perch', { exact: true })).toBeVisible();
    await expect(main.getByText('Devices: 0 of 10 included')).toBeVisible();
  });

  await test.step('they choose Builder and land on the checkout for it', async () => {
    await main.getByRole('button', { name: 'Upgrade to builder' }).click();
    await expect(page.getByRole('heading', { name: 'Stripe stub: checkout' })).toBeVisible();
    checkout = await readCheckout(page);
    const asked = [0, 1, 2, 3].map((at) => checkout.form.get(`line_items[${at}][price]`));
    expect(asked).toEqual([...await priceIds(BUILDER_PRICES), null]);
  });

  await test.step('they pay and come back to a page that waits for the plan', async () => {
    checkout.session = await payCheckout(checkout, BUILDER_PRICES);
    await page.goto(checkout.session.success_url);
    await expect(main.getByText('Payment received.')).toBeVisible();
    await expect(main.getByText('perch', { exact: true })).toBeVisible();
  });

  await test.step('Stripe reports the payment and the page shows the Builder plan', async () => {
    await sendWebhook('checkout.session.completed', checkout.session);
    await expect(main.getByText('builder', { exact: true })).toBeVisible();
    await expect(main.getByText('active', { exact: true })).toBeVisible();
    await expect(main.getByText('0 / 1500000', { exact: true })).toBeVisible();
    await expect(main.getByText('Devices: 0 of 50 included')).toBeVisible();
  });

  await test.step('they create a flock', async () => {
    await page.getByRole('link', { name: 'Dashboard', exact: true }).click();
    await createFlock(page, 'Pier signs');
  });

  await test.step('they move the flock into the organization', async () => {
    await transferFlock(page, 'Harbour Lights');
  });

  await test.step('they register a pigeon and copy its token and endpoint', async () => {
    const { token } = await createPigeon(page, 'Pier 4 sign');
    sign = device({ endpoint: await copiedEndpoint(page), token });
    await expect(main.getByText("This pigeon hasn't reported yet.")).toBeVisible();
  });

  await test.step('the device reads its shadow', async () => {
    firstRead = await sign.readShadow();
    expect(firstRead.target_config).toEqual({});
  });

  await test.step('the device reports what it runs', async () => {
    await sign.reportShadow({ brightness: 40, page_seconds: 12 }, firstRead.target_version);
  });

  await test.step('the device reads its report back', async () => {
    const shadow = await sign.readShadow();
    expect(shadow.current_config).toEqual({ brightness: 40, page_seconds: 12 });
  });

  await test.step('the dashboard shows what the device reported', async () => {
    await page.reload();
    // Nobody has set a target yet, so these can only be the device's own.
    await expect(shadowCard.getByText('"brightness": 40')).toBeVisible();
    await expect(shadowCard.getByText('"page_seconds": 12')).toBeVisible();
    await expect(main.getByText("This pigeon hasn't reported yet.")).toBeHidden();
  });

  await test.step('they set a new target for the device', async () => {
    await shadowCard.getByRole('button', { name: 'Edit', exact: true }).click();
    const editor = page.getByRole('dialog').filter({ hasText: 'Configure Pigeon Shadow' });
    await editor.getByRole('textbox').fill('{ "brightness": 85, "page_seconds": 12 }');
    await editor.getByRole('button', { name: 'Save Changes' }).click();
    await expect(editor).toBeHidden();
    await expect(shadowCard.getByText('"brightness": 85')).toBeVisible();
  });

  await test.step("the device's next read holds the new target", async () => {
    newTarget = await sign.readShadow();
    expect(newTarget.target_config).toEqual({ brightness: 85, page_seconds: 12 });
    expect(newTarget.target_version).toBeGreaterThan(firstRead.target_version);
    // Only the device says what it runs, so its last report stands.
    expect(newTarget.current_config).toEqual({ brightness: 40, page_seconds: 12 });
  });

  await test.step('the device reports that it runs the new target', async () => {
    await sign.reportShadow({ brightness: 85, page_seconds: 12 }, newTarget.target_version);
  });

  await test.step('the device reads back the new config and its version', async () => {
    const shadow = await sign.readShadow();
    expect(shadow.current_config).toEqual({ brightness: 85, page_seconds: 12 });
    expect(shadow.current_version).toBe(newTarget.target_version);
  });
});
