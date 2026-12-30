import { expect } from './test.js';

/** Creates an organization from the menu and ends on the organization's own page. */
export async function createOrganization(page, name) {
  await page.getByRole('button', { name: 'User menu' }).click();
  await page.getByRole('link', { name: 'Organizations' }).click();
  // The menu stays open over the page's button until something else is clicked.
  await page.getByRole('heading', { name: 'Organizations (0)' }).click();
  await page.getByRole('button', { name: 'Create Organization' }).click();
  const form = page.getByRole('dialog').filter({ hasText: 'Create Organization' });
  // The business fields stay empty: a tax number would go to a service outside this machine.
  await form.getByPlaceholder('e.g. Pioneer Valley Transit Authority').fill(name);
  await form.getByRole('button', { name: 'Create', exact: true }).click();
  await page.getByRole('link', { name }).click();
  await expect(page.getByRole('heading', { name, exact: true })).toBeVisible();
}

/** Moves the flock whose page is open into an organization. */
export async function transferFlock(page, organization) {
  await page.getByRole('button', { name: 'Transfer to org' }).click();
  await page.getByRole('combobox').selectOption({ label: organization });
  await page.getByRole('button', { name: 'Transfer', exact: true }).click();
  await expect(page.getByRole('link', { name: 'Org', exact: true })).toBeVisible();
}
