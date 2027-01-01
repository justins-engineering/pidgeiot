import { waitUntilStill } from './org-visits.js';
import { become, newPerson, send } from './roles-people.js';
import { openPage } from './signin-customer.js';
import { payCheckout, readCheckout, sendWebhook } from './stripe.js';
import { expect } from './test.js';

/** Makes an organization on a paid plan for whoever is signed in. Returns its id. */
export async function newPaidOrganization(page, name, plan) {
  const { id } = (await send(page, 'POST', '/orgs', 201, { name })).json();
  const { url } = (await send(page, 'POST', `/orgs/${id}/billing/checkout`, 200, { plan })).json();
  await page.goto(url);
  const paid = await payCheckout(await readCheckout(page),
    [plan, 'message-overage', `device-overage-${plan}`]);
  await sendWebhook('checkout.session.completed', paid);
  await openPage(page, '/');
  await waitForPlan(page, id, plan);
  return { id, subscription: paid.subscription, customer: paid.customer };
}

/**
 * Ends the organization's subscription at Stripe, as whoever is signed in and owns it. Its people
 * stay, and it may subscribe again.
 */
export async function endSubscription(page, { id, subscription, customer }, plan) {
  const stored = await fetch(
    `${process.env.TEST_STRIPE_STUB_URL}/_stub/subscriptions/${subscription}`,
    {
      method: 'PUT',
      headers: { authorization: `Bearer ${process.env.TEST_STRIPE_SECRET_KEY}` },
      body: JSON.stringify({
        customer,
        status: 'canceled',
        metadata: { plan, org_id: id },
        items: { data: [{ price: { lookup_key: plan } }] },
      }),
    },
  );
  expect(stored.status, 'the Stripe stub keeps the ended subscription').toBe(200);
  await sendWebhook('customer.subscription.deleted', await stored.json());
  await waitForPlan(page, id, 'perch');
}

/** Waits until the organization is served on this plan, as its owner reads it. */
export async function waitForPlan(page, id, plan) {
  await expect.poll(async () => {
    const overview = (await send(page, 'GET', `/orgs/${id}/billing`, 200)).json();
    return overview.effective_plan;
  }, { message: 'the plan the organization is served on', timeout: 30_000 }).toBe(plan);
}

/** Makes a new customer and lets them into the organization, at the owner's invitation. */
export async function letIn(page, owner, organization, role) {
  const person = await newPerson(page);
  await become(page, owner);
  const invited = await send(page, 'POST', `/orgs/${organization}/invites`, 201,
    { email: person.email, role });
  await become(page, person);
  await send(page, 'POST', '/invites/accept', 201, { token: invited.json().token });
  return person;
}

/** Opens the organization's page as someone and waits until it has all it asked for. */
export async function openOrganization(page, person, organization) {
  await become(page, person);
  await untilAtRest(page, () => openPage(page, `/orgs/${organization}`));
}

/**
 * Does something on the page and waits until no request has run for half a second, so that what
 * the page lacks is not still on its way.
 */
export async function untilAtRest(page, act) {
  const running = new Set();
  let changed = Date.now();
  const began = (request) => { running.add(request); changed = Date.now(); };
  const ended = (request) => { running.delete(request); changed = Date.now(); };
  page.on('request', began);
  page.on('requestfinished', ended);
  page.on('requestfailed', ended);
  try {
    await act();
    changed = Date.now();
    await expect.poll(() => running.size === 0 && Date.now() - changed > 500,
      { message: 'the page asks for nothing more', intervals: [100] }).toBe(true);
  } finally {
    page.off('request', began);
    page.off('requestfinished', ended);
    page.off('requestfailed', ended);
  }
  await waitUntilStill(page);
}
