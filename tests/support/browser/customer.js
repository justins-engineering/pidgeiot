import { randomBytes, randomUUID } from 'node:crypto';
import { expect } from './test.js';

// No test may save a well-formed EU VAT number. The backend then asks the real EU service, at an
// address that no setting changes and that has no stub yet.

// A page shows its buttons before they work; the app raises this flag once they do.
async function open(page, path) {
  await page.goto(path);
  await page.waitForFunction(() => window.__pidgeiot_err?.boot === true);
}

async function verificationCode(email) {
  const mailUrl = process.env.TEST_MAIL_URL;
  if (!mailUrl) throw new Error('TEST_MAIL_URL is not set. Run the tests through scripts/test.');
  let mail;
  await expect
    .poll(
      async () => {
        const reply = await fetch(`${mailUrl}/mail`);
        const { mailItems } = await reply.json();
        mail = mailItems.find((item) => item.toAddresses.includes(email));
        return Boolean(mail);
      },
      { message: 'the verification mail arrives', timeout: 30_000 },
    )
    .toBe(true);
  const code = mail.subject.match(/\b\d{6}\b/);
  expect(code, 'the mail subject holds a six digit code').not.toBeNull();
  return code[0];
}

/** Makes a new customer through the dashboard's own forms and leaves them signed in. */
export async function signUpAndSignIn(page) {
  const email = `customer-${randomUUID()}@example.com`;
  // The form asks for a digit, a capital and a small letter.
  const password = `Aa1${randomBytes(18).toString('base64url')}`;
  const main = page.getByRole('main');

  await open(page, '/registration');
  await main.getByLabel('E-Mail').fill(email);
  await main.getByRole('button', { name: 'Sign up', exact: true }).click();

  // The password field stays locked until the terms are agreed to.
  await expect(main.getByRole('textbox', { name: 'Password' })).toBeVisible();
  await main.getByRole('checkbox', { name: /I have read and agree/ }).check();
  await main.getByRole('textbox', { name: 'Password' }).fill(password);
  await main.getByRole('button', { name: 'Sign up', exact: true }).click();

  await expect(main.getByRole('heading', { name: 'Account Verification' })).toBeVisible();
  await main.getByLabel('Verification code').fill(await verificationCode(email));
  await main.getByRole('button', { name: 'Continue' }).click();

  await expect(main.getByRole('heading', { name: 'Sign In' })).toBeVisible();
  const passwordForm = main.getByRole('group', { name: 'Password' });
  await passwordForm.getByLabel('E-Mail').fill(email);
  await passwordForm.getByRole('textbox', { name: 'Password' }).fill(password);
  await passwordForm.getByRole('button', { name: 'Sign in with password' }).click();

  // The tick at sign-up is not on record, so the first sign-in asks once more and records it.
  await expect(main.getByRole('heading', { name: 'Confirm the Terms of Service' })).toBeVisible();
  await main.getByRole('checkbox', { name: /I have read and agree/ }).check();
  await main.getByRole('button', { name: 'Confirm' }).click();
  await expect(main.getByRole('heading', { name: 'Welcome to PidgeIoT' })).toBeVisible();
}

/** Creates a flock from the welcome page and ends on the flock's own page. */
export async function createFlock(page, name) {
  await page.getByRole('link', { name: 'Create a Flock' }).click();
  await page.getByRole('button', { name: 'Create Flock' }).click();
  const form = page.getByRole('dialog').filter({ hasText: 'Create New Flock' });
  await form.getByPlaceholder('Name').fill(name);
  await form.getByRole('button', { name: 'Create', exact: true }).click();
  await page.getByRole('link', { name }).click();
  await expect(page.getByRole('heading', { name, exact: true })).toBeVisible();
}

/**
 * Registers a pigeon from its flock's page and ends on the pigeon's own page. Returns the id and
 * the token a customer would paste into a device build.
 */
export async function createPigeon(page, name) {
  await page.getByRole('button', { name: 'Register Pigeon' }).click();
  const form = page.getByRole('dialog', { name: 'Register New Pigeon' });
  await form.getByPlaceholder('e.g., Sensor Node Alpha').fill(name);
  await form.getByRole('button', { name: 'Register Device' }).click();

  const credentials = page.getByRole('dialog', { name: /Device Credentials/ });
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  const copied = async (button) => {
    await page.evaluate(() => navigator.clipboard.writeText(''));
    await credentials.getByRole('button', { name: button }).click();
    await page.waitForFunction(async () => (await navigator.clipboard.readText()) !== '');
    return page.evaluate(() => navigator.clipboard.readText());
  };
  const token = await copied('Copy Device token');
  const endpoint = await copied('Copy Device endpoint');
  // Closing the credentials opens the new pigeon's page.
  await credentials.getByRole('button', { name: "I've Saved These" }).click();
  await expect(page.getByRole('heading', { name, exact: true })).toBeVisible();
  return { token, id: new URL(endpoint).pathname.split('/').pop() };
}
