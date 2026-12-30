import { visit } from '../support/browser/company-visit.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { expect, test } from '../support/browser/test.js';

const MESSAGE = 'The shadow editor loses my edits.';

// The form is for a visitor who is not signed in too.
test.use({ storageState: { cookies: [], origins: [] } });

test('a visitor whose feedback is refused in a full hour is told what to do', async ({ page }) => {
  // The test stack names nobody to mail feedback to, so its backend never fills an hour.
  await page.route('**/feedback', (route) => route.fulfill({
    status: 503,
    headers: {
      'Access-Control-Allow-Origin': new URL(page.url()).origin,
      'Access-Control-Allow-Credentials': 'true',
      'Access-Control-Allow-Headers': 'Accept, Content-Type',
    },
    body: 'Service Unavailable: Try again later',
  }));
  const form = page.getByRole('dialog');

  await test.step('they open the form from the foot of the page', async () => {
    await visit(page, '/about/');
    await page.getByRole('contentinfo').getByRole('button', { name: 'Send Feedback' }).click();
    await expect(form.getByRole('heading', { name: 'Send Feedback' })).toBeVisible();
  });

  await test.step('they send a message', async () => {
    await form.getByLabel('Message').fill(MESSAGE);
    await form.getByRole('button', { name: 'Send Feedback' }).click();
  });

  await test.step('they are told to try later or write another way', async () => {
    await expect(form.getByRole('alert')).toContainText('try again in an hour');
    await expect(form.getByRole('alert')).toContainText('contact page');
  });

  await expectGoodLayout(page);

  await test.step('their message is still in the form', async () => {
    await expect(form.getByLabel('Message')).toHaveValue(MESSAGE);
  });
});
