import { mailedCode, newCustomer, openPage } from './signin-customer.js';
import { expect } from './test.js';

// Four people for one organization take too long through the forms, which other tests cover. They
// sign up through the routes those forms call, from a page of the dashboard, so that the browser
// keeps their cookies as it does for a customer.

async function call(page, base, method, route, body) {
  const address = new URL(route, base);
  // A session's cookie goes only to the host name the dashboard itself is served from.
  address.hostname = new URL(page.url()).hostname;
  const { status, text } = await page.evaluate(async ([target, verb, sent]) => {
    const reply = await fetch(target, {
      method: verb,
      credentials: 'include',
      headers: { accept: 'application/json', ...(sent && { 'content-type': 'application/json' }) },
      body: sent && JSON.stringify(sent),
    });
    return { status: reply.status, text: await reply.text() };
  }, [address.href, method, body]);
  return { status, json: () => JSON.parse(text) };
}

/** Calls a backend route as whoever is signed in on the page, and fails on any other status. */
export async function send(page, method, route, status, body) {
  const reply = await call(page, process.env.TEST_API_URL, method, route, body);
  expect(reply.status, `the backend's answer to ${method} ${route}`).toBe(status);
  return reply;
}

const askKratos = (page, method, route, body) =>
  call(page, process.env.TEST_KRATOS_URL, method, route, body);

/** Fills in one step of a Kratos form and sends it. */
async function submit(page, form, fields, status) {
  const { attributes: csrf } = form.ui.nodes.find((node) => node.attributes.name === 'csrf_token');
  const { pathname, search } = new URL(form.ui.action);
  const reply = await askKratos(page, 'POST', pathname + search,
    { ...fields, csrf_token: csrf.value });
  expect(reply.status, `Kratos's answer to ${pathname}`).toBe(status);
  return reply.json();
}

/** Makes a new customer, who has accepted the terms, and leaves them signed in. */
export async function newPerson(page) {
  const { email, password } = newCustomer();
  await page.context().clearCookies();
  await openPage(page, '/');
  const start = async (kind) =>
    (await askKratos(page, 'GET', `/self-service/${kind}/browser`)).json();

  // Sign-up has two steps. Kratos answers 400 to the first and shows the next step's fields.
  const profile = { traits: { email } };
  const second = await submit(page, await start('registration'),
    { method: 'profile', ...profile }, 400);
  const { continue_with: next } = await submit(page, second,
    { method: 'password', password, ...profile }, 200);
  const { flow } = next.find(({ action }) => action === 'show_verification_ui');
  const verification = await askKratos(page, 'GET',
    `/self-service/verification/flows?id=${flow.id}`);
  await submit(page, verification.json(), { method: 'code', code: await mailedCode(email) }, 200);
  await submit(page, await start('login'),
    { method: 'password', identifier: email, password }, 200);
  await send(page, 'POST', '/account/terms', 200);
  // Where the sign-in form sends a customer: here the dashboard notes that they are signed in.
  await page.goto('/session/local?state=true');
  await expectSignedIn(page);
  return { email, cookies: await page.context().cookies() };
}

/** Signs in someone made by newPerson, in place of whoever is signed in. */
export async function become(page, { cookies }) {
  await page.context().clearCookies();
  await page.context().addCookies(cookies);
  await openPage(page, '/');
  await expectSignedIn(page);
}

async function expectSignedIn(page) {
  await expect(page.getByRole('button', { name: 'User menu' })).toBeVisible();
}
