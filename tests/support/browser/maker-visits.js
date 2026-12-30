import { expect } from './test.js';

/**
 * The link in the invitation mailed to an address. The backend's own mail does not reach the mail
 * catcher: wrangler keeps it, the newest first.
 */
export async function mailedInvitation(email) {
  const route = '/cdn-cgi/local/explorer/api/local/email/sending';
  const mails = new URL(route, process.env.TEST_API_URL);
  const read = async (query) => {
    const reply = await fetch(`${mails}?${new URLSearchParams(query)}`);
    expect(reply.status, "wrangler's answer about the mail it kept").toBe(200);
    return (await reply.json()).result;
  };
  let invitation;
  await expect
    .poll(
      async () => {
        const kept = await read({ per_page: 100 });
        invitation = kept.find(({ to }) => to.includes(email));
        return Boolean(invitation);
      },
      { message: 'the invitation arrives', timeout: 30_000 },
    )
    .toBe(true);
  const { text } = await read({ email_id: invitation.messageId });
  const link = text.match(/https?:\/\/\S+\/invite\?token=[\w-]+/);
  expect(link, 'the invitation holds a link').not.toBeNull();
  return link[0];
}

/** Sends one reading the way the device does, with the endpoint and token it was given. */
export async function reportReading({ endpoint, token }, metrics) {
  // The test stack serves the same address without TLS.
  const reply = await fetch(`${endpoint.replace(/^https:/, 'http:')}/telemetry`, {
    method: 'POST',
    headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json' },
    body: JSON.stringify(metrics),
  });
  // docs/api.md: 202 where reports go through a queue, 200 where they do not.
  expect([200, 202], "the backend's answer to the device's reading").toContain(reply.status);
}

/** The status a route of the backend answers with to whoever is signed in on the page. */
export function statusFor(page, route) {
  const address = new URL(route, process.env.TEST_API_URL);
  // The session's cookie goes only to the host name the dashboard itself is served from.
  address.hostname = new URL(page.url()).hostname;
  return page.evaluate(async (target) =>
    (await fetch(target, { credentials: 'include' })).status, address.href);
}
