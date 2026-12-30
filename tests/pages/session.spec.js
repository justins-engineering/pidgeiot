import { expectGoodLayout } from '../support/browser/layout.js';
import { expect, test } from '../support/browser/test.js';

const FOUR_HOURS = 4 * 60 * 60 * 1000;

test('a customer looks up the session they are signed in with', async ({ page, request }) => {
  const main = page.getByRole('main');
  const cell = (name) => main.getByRole('row')
    .filter({ has: page.getByRole('rowheader', { name, exact: true }) }).getByRole('cell');
  let session;

  await test.step('the sign-in service holds their session', async () => {
    const reply = await request.get(`${process.env.TEST_KRATOS_URL}/sessions/whoami`);
    expect(reply.status()).toBe(200);
    session = await reply.json();
  });

  await test.step('they open the session page', async () => {
    await page.goto('/session');
    await expect(main.getByRole('heading', { name: 'Session Info' })).toBeVisible();
  });

  await test.step('it shows that session, made with a password', async () => {
    await expect(cell('ID')).toHaveText(session.id);
    await expect(cell('Active')).toHaveText('true');
    await expect(main.getByRole('cell', { name: 'Password', exact: true })).toBeVisible();
    await expect(main.getByText(session.identity.traits.email).first()).toBeVisible();
  });

  await test.step('it shows that the session ends four hours after the sign-in', async () => {
    const signedIn = Date.parse(await cell('Authenticated').innerText());
    const ends = Date.parse(await cell('Expires').innerText());
    expect(signedIn).toBe(Date.parse(session.authenticated_at));
    expect(ends).toBe(Date.parse(session.expires_at));
    expect(ends).toBe(signedIn + FOUR_HOURS);
  });

  await expectGoodLayout(page);
});
