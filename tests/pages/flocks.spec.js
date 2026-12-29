import { expectGoodLayout } from '../support/browser/layout.js';
import { expect, test } from '../support/browser/test.js';

test('a customer finds the flock they created', async ({ page }) => {
  await test.step('they open their flocks', async () => {
    await page.goto('/flocks');
  });

  await test.step('the flock they named "Porch lights" is there', async () => {
    await expect(page.getByRole('heading', { name: 'Porch lights', exact: true })).toBeVisible();
  });

  await expectGoodLayout(page);
});
