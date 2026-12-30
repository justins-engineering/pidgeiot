import { expect } from './test.js';

/** Reads a route of the backend as the customer who is signed in on the page. */
export async function readAs(page, route) {
  const address = new URL(route, process.env.TEST_API_URL);
  // The session's cookie goes only to the host name the dashboard itself is served from.
  address.hostname = new URL(page.url()).hostname;
  const { status, body } = await page.evaluate(async (target) => {
    const reply = await fetch(target, { credentials: 'include' });
    return { status: reply.status, body: await reply.text() };
  }, address.href);
  expect(status, `the backend's answer to ${route}`).toBe(200);
  return JSON.parse(body);
}

/** The card of a pigeon's page that says who has access to it. */
export function accessCard(page) {
  return page.getByRole('main').locator('section')
    .filter({ has: page.getByRole('heading', { name: 'Access Control List' }) });
}

/**
 * Leaves one card of the page to be seen and every other thing in its place, so that the layout
 * check judges that card alone. A reload brings the rest back.
 */
export async function showOnly(card) {
  const page = card.page();
  await card.evaluate((element) => element.setAttribute('data-test-shown', ''));
  await page.addStyleTag({
    content: `body * { visibility: hidden !important; }
      [data-test-shown], [data-test-shown] * { visibility: visible !important; }`,
  });
  // A role is not found inside a hidden part, so the card's own locator no longer finds it.
  await expect(page.locator('[data-test-shown]')).toBeVisible();
}
