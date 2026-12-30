import { expectGoodLayout } from '../support/browser/layout.js';
import { openPage } from '../support/browser/org-visits.js';
import { expect, test } from '../support/browser/test.js';

test('a customer makes a dashboard and finds it in their list', async ({ page }) => {
  const main = page.getByRole('main');

  await test.step('they open their dashboards', async () => {
    await openPage(page, '/dashboards');
    await expect(main.getByRole('heading', { name: 'Dashboards', exact: true })).toBeVisible();
    await expect(main.getByRole('link', { name: 'Fleet overview' })).toBeVisible();
  });

  await test.step('they start a new one for themselves', async () => {
    await main.getByRole('button', { name: 'New dashboard' }).click();
    await main.getByRole('textbox', { name: 'Name' }).fill('Boat shed');
    await expect(main.getByRole('combobox', { name: 'Belongs to' }).locator('option:checked'))
      .toHaveText('Me (personal)');
  });
  await expectGoodLayout(page);

  await test.step('it opens, still empty', async () => {
    await main.getByRole('button', { name: 'Create', exact: true }).click();
    await expect(main.getByRole('heading', { name: 'Boat shed', exact: true })).toBeVisible();
    await expect(main.getByText('No widgets yet')).toBeVisible();
  });

  await test.step('the list shows it as personal and without widgets', async () => {
    await main.getByRole('link', { name: 'All dashboards' }).click();
    await expect(main.getByRole('link', { name: 'Boat shed Personal 0 widgets', exact: true }))
      .toBeVisible();
  });
  await expectGoodLayout(page);
});
