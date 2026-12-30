import { createOrganization } from './organization.js';
import { payCheckout, readCheckout, sendWebhook } from './stripe.js';
import { expect } from './test.js';

// The lookup keys of the prices docs/api.md lists for a checkout.
const BUILDER_PRICES = ['builder', 'message-overage', 'device-overage-builder'];

/** Makes an organization on the Builder plan, since the free plan has one seat only. */
export async function createPaidOrganization(page, name) {
  const main = page.getByRole('main');
  await createOrganization(page, name);
  await main.getByRole('button', { name: 'Upgrade to builder' }).click();
  await expect(page.getByRole('heading', { name: 'Stripe stub: checkout' })).toBeVisible();
  const checkout = await readCheckout(page);
  const paid = await payCheckout(checkout, BUILDER_PRICES);
  await sendWebhook('checkout.session.completed', paid);
  await page.goto(paid.success_url);
  await expect(main.getByText('Devices: 0 of 50 included')).toBeVisible();
}

/** Invites an address from the organization's page that is open. Returns the link it shows once. */
export async function inviteMember(page, email) {
  await page.getByPlaceholder('teammate@example.com').fill(email);
  await page.getByRole('button', { name: 'Send invite' }).click();
  const link = page.getByText(/^https?:\/\/\S+\/invite\?token=\S+$/);
  await expect(link).toBeVisible();
  return link.innerText();
}
