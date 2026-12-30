import { createFlock, createPigeon, signUpAndSignIn } from '../support/browser/customer.js';
import { copiedEndpoint, device } from '../support/browser/device.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { asAnotherCustomer, openPage } from '../support/browser/org-visits.js';
import { expect, test } from '../support/browser/test.js';

async function createDashboard(page, name) {
  const main = page.getByRole('main');
  await openPage(page, '/dashboards');
  await main.getByRole('button', { name: 'New dashboard' }).click();
  await main.getByRole('textbox', { name: 'Name' }).fill(name);
  await main.getByRole('button', { name: 'Create', exact: true }).click();
  await expect(main.getByRole('heading', { name, exact: true })).toBeVisible();
}

test.describe('with a pigeon that has reported', () => {
  // The shared customer has no pigeon, and one added there would show in the other page tests.
  test.use({ storageState: { cookies: [], origins: [] } });

  test('a customer arranges a dashboard, copies it and deletes the copy', async ({ page }) => {
    const main = page.getByRole('main');
    const editor = page.getByRole('dialog').filter({ hasText: 'Add widget' });
    const widgets = main.getByRole('heading', { level: 2 });
    const addWidget = async (kind, title, fill) => {
      await main.getByRole('button', { name: 'Add widget' }).click();
      await editor.getByRole('combobox', { name: 'Widget kind' }).selectOption({ label: kind });
      await editor.getByRole('textbox', { name: 'Title (optional)' }).fill(title);
      await fill();
      await editor.getByRole('button', { name: 'Add', exact: true }).click();
      await expect(main.getByRole('heading', { name: title, exact: true })).toBeVisible();
    };
    const chooseFlock = () =>
      editor.getByRole('combobox', { name: 'Flock' }).selectOption({ label: 'Pier signs' });

    await test.step('they have a pigeon that reports a brightness of 40', async () => {
      await signUpAndSignIn(page);
      await createFlock(page, 'Pier signs');
      const { token } = await createPigeon(page, 'Pier 4 sign');
      const sign = device({ endpoint: await copiedEndpoint(page), token });
      const { target_version: version } = await sign.readShadow();
      await sign.reportShadow({ brightness: 40 }, version);
    });

    await test.step('they create a dashboard and edit it', async () => {
      await createDashboard(page, 'Pier office');
      await main.getByRole('button', { name: 'Edit', exact: true }).click();
    });

    await test.step('they add a note', async () => {
      await addWidget('Text note', 'Who to call', () =>
        editor.getByRole('textbox', { name: 'Text', exact: true })
          .fill('Call the pier office at ext 412.'));
    });

    await test.step("they add the flock's status table", async () => {
      await addWidget('Flock status table', 'Signs', chooseFlock);
    });

    await test.step("they add the pigeon's brightness", async () => {
      await addWidget('Config key', 'Brightness now', async () => {
        await chooseFlock();
        await editor.getByRole('combobox', { name: 'Pigeon' })
          .selectOption({ label: 'Pier 4 sign' });
        await editor.getByRole('radio', { name: 'brightness' }).check();
      });
      await expect(widgets).toHaveText(['Who to call', 'Signs', 'Brightness now']);
    });

    await test.step('they move the brightness above the table and rename the page', async () => {
      await main.getByRole('button', { name: 'Move up' }).nth(2).click();
      await expect(widgets).toHaveText(['Who to call', 'Brightness now', 'Signs']);
      await main.getByRole('textbox', { name: 'Dashboard name' }).fill('Night shift');
    });
    await expectGoodLayout(page);

    const showsWhatWasSaved = async () => {
      await expect(widgets).toHaveText(['Who to call', 'Brightness now', 'Signs']);
      await expect(main.getByText('Call the pier office at ext 412.', { exact: true }))
        .toBeVisible();
      await expect(main).toMatchAriaSnapshot(`
        - heading "Brightness now" [level=2]
        - text: /Target not set Reported 40 Applied/
      `);
      await expect(main.getByRole('row', { name: /^Pier 4 sign Online .* Applied$/ }))
        .toBeVisible();
    };

    await test.step('they save it, and it is the same after a reload', async () => {
      await main.getByRole('button', { name: 'Save', exact: true }).click();
      await expect(main.getByRole('button', { name: 'Copy to my dashboards' })).toBeVisible();
      await openPage(page, page.url());
      await expect(main.getByRole('heading', { name: 'Night shift', exact: true })).toBeVisible();
      await showsWhatWasSaved();
    });
    await expectGoodLayout(page);

    await test.step('they copy it, and the copy holds the same widgets', async () => {
      await main.getByRole('button', { name: 'Copy to my dashboards' }).click();
      await expect(main.getByRole('heading', { name: 'Night shift (copy)', exact: true }))
        .toBeVisible();
      await showsWhatWasSaved();
    });

    await test.step('they delete the copy, and only the first one is left', async () => {
      await main.getByRole('button', { name: 'Edit', exact: true }).click();
      await main.getByRole('button', { name: 'Delete dashboard' }).click();
      await main.getByRole('button', { name: 'Delete', exact: true }).click();
      await expect(main.getByRole('link', { name: 'Night shift Personal 3 widgets', exact: true }))
        .toBeVisible();
      await expect(main.getByRole('link', { name: /^Night shift \(copy\)/ })).toHaveCount(0);
    });
  });
});

test("a customer cannot open another customer's dashboard", async ({ page }) => {
  const main = page.getByRole('main');
  let address;

  await test.step('another customer makes a dashboard', async () => {
    address = await asAnotherCustomer(page, async () => {
      await createDashboard(page, 'Ferry crew');
      return page.url();
    });
  });

  await test.step('its address tells them it was not found', async () => {
    await page.goto(address);
    await expect(main.getByRole('heading', { name: 'Dashboard not found' })).toBeVisible();
    await expect(main.getByText('Ferry crew')).toHaveCount(0);
  });
  await expectGoodLayout(page);
});
