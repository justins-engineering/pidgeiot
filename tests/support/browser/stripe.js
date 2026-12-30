import { createHmac, randomUUID } from 'node:crypto';
import { expect } from './test.js';

// Plays Stripe's part of a payment, which the stub leaves to the test.

function setting(name) {
  const value = process.env[name];
  if (!value) throw new Error(`${name} is not set. Run the tests through scripts/test.`);
  return value;
}

async function askStub(path, options) {
  const reply = await fetch(`${setting('TEST_STRIPE_STUB_URL')}${path}`, {
    ...options,
    headers: { authorization: `Bearer ${setting('TEST_STRIPE_SECRET_KEY')}` },
  });
  expect(reply.status, `the Stripe stub answers ${path}`).toBe(200);
  return reply.json();
}

/**
 * Reads the checkout whose page the browser is on: the session Stripe holds, and the form the
 * backend made it from.
 */
export async function readCheckout(page) {
  const id = new URL(page.url()).pathname.split('/').pop();
  const { data } = await askStub('/v1/checkout/sessions?limit=100');
  const session = data.find((known) => known.id === id);
  expect(session, 'Stripe holds the checkout session of this page').toBeDefined();
  const requests = await askStub(
    `/_stub/requests?contains=${encodeURIComponent(session.client_reference_id)}`,
  );
  const [made] = requests
    .filter(({ method, path }) => method === 'POST' && path === '/v1/checkout/sessions')
    .reverse();
  return { session, form: new URLSearchParams(made.body) };
}

/** The ids of the prices that Stripe holds under these lookup keys, in the same order. */
export async function priceIds(lookupKeys) {
  const query = lookupKeys.map((key) => `lookup_keys[]=${encodeURIComponent(key)}`).join('&');
  const { data } = await askStub(`/v1/prices?${query}`);
  return lookupKeys.map((key) => data.find((price) => price.lookup_key === key).id);
}

/**
 * Pays a checkout: the stub then holds a subscription to these prices. Returns the completed
 * session for the webhook; the stub itself still lists the session as open.
 */
export async function payCheckout({ session, form }, lookupKeys) {
  const subscription = `sub_${randomUUID().replaceAll('-', '')}`;
  await askStub(`/_stub/subscriptions/${subscription}`, {
    method: 'PUT',
    body: JSON.stringify({
      customer: session.customer,
      // Stripe copies these from the checkout to the subscription it makes.
      metadata: {
        plan: form.get('subscription_data[metadata][plan]'),
        org_id: form.get('subscription_data[metadata][org_id]'),
      },
      items: { data: lookupKeys.map((key) => ({ price: { lookup_key: key } })) },
    }),
  });
  return { ...session, status: 'complete', payment_status: 'paid', subscription, url: null };
}

/** Sends one event the way Stripe does, signed as its page on webhook signatures says. */
export async function sendWebhook(type, object) {
  const created = Math.floor(Date.now() / 1000);
  const body = JSON.stringify({
    id: `evt_${randomUUID().replaceAll('-', '')}`,
    object: 'event',
    api_version: '2026-12-16.endive',
    created,
    data: { object },
    livemode: false,
    pending_webhooks: 1,
    request: { id: null, idempotency_key: null },
    type,
  });
  const signature = createHmac('sha256', setting('TEST_STRIPE_WEBHOOK_SECRET'))
    .update(`${created}.${body}`)
    .digest('hex');
  const reply = await fetch(`${setting('TEST_API_URL')}/billing/webhook`, {
    method: 'POST',
    headers: {
      'content-type': 'application/json',
      'stripe-signature': `t=${created},v1=${signature}`,
    },
    body,
  });
  expect(reply.status, `the backend takes the ${type} webhook`).toBe(200);
}
