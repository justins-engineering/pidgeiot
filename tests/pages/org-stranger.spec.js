import { expectGoodLayout } from '../support/browser/layout.js';
import { createOrganization } from '../support/browser/organization.js';
import { asAnotherCustomer } from '../support/browser/org-visits.js';
import { expect, test } from '../support/browser/test.js';

test('a customer cannot open an organization they do not belong to', async ({ page }) => {
  const main = page.getByRole('main');
  let address;

  await test.step('another customer creates an organization', async () => {
    address = await asAnotherCustomer(page, async () => {
      await createOrganization(page, 'Ferry Crew');
      return page.url();
    });
  });

  await test.step('its address tells them they are not a member', async () => {
    const { pathname } = new URL(address);
    // The page's own document has the same path. The page shows any failed answer as a refusal.
    const answer = page.waitForResponse((reply) => new URL(reply.url()).pathname === pathname &&
      reply.request().method() === 'GET' && reply.request().resourceType() === 'fetch');
    await page.goto(address);
    expect((await answer).status()).toBe(403);
    await expect(main.getByRole('heading', { name: 'Organization unavailable' })).toBeVisible();
    await expect(main.getByText("you're not a member of it")).toBeVisible();
    await expect(main.getByText('Ferry Crew')).toHaveCount(0);
  });
  await expectGoodLayout(page);
});
