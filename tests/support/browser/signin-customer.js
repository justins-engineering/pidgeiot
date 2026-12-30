import { randomBytes, randomUUID } from 'node:crypto';
import { expect } from './test.js';

// The sign-up of customer.js in parts, for a test that stops halfway, needs the password again or
// chooses the address.

/** Opens a page and waits until its buttons work; it shows them before that. */
export async function openPage(page, path) {
  await page.goto(path);
  await page.waitForFunction(() => window.__pidgeiot_err?.boot === true);
}

/** An address and a password no one has used yet. */
export function newCustomer() {
  return {
    // Short enough to be read whole in a text box on a phone.
    email: `c-${randomUUID().slice(0, 13)}@example.com`,
    password: newPassword(),
  };
}

// The form asks for a digit, a capital and a small letter.
export function newPassword() {
  return `Aa1${randomBytes(18).toString('base64url')}`;
}

/** The six digit code last mailed to an address, other than those the test has already seen. */
export async function mailedCode(email, seen = []) {
  const mailUrl = process.env.TEST_MAIL_URL;
  if (!mailUrl) throw new Error('TEST_MAIL_URL is not set. Run the tests through scripts/test.');
  let code;
  await expect
    .poll(
      async () => {
        const reply = await fetch(`${mailUrl}/mail`);
        const { mailItems } = await reply.json();
        code = mailItems
          .filter(({ toAddresses }) => toAddresses.includes(email))
          .map(({ subject }) => subject.match(/\b\d{6}\b/)?.[0])
          .find((mailed) => mailed && !seen.includes(mailed));
        return Boolean(code);
      },
      { message: 'a mail with a new code arrives', timeout: 30_000 },
    )
    .toBe(true);
  return code;
}

/** Fills in both steps of the sign-up form and ends on the page that asks for the mailed code. */
export async function signUp(page, { email, password }) {
  const main = page.getByRole('main');
  await openPage(page, '/registration');
  await main.getByLabel('E-Mail').fill(email);
  await main.getByRole('button', { name: 'Sign up', exact: true }).click();
  await expect(main.getByRole('textbox', { name: 'Password' })).toBeVisible();
  await main.getByRole('checkbox', { name: /I have read and agree/ }).check();
  await main.getByRole('textbox', { name: 'Password' }).fill(password);
  await main.getByRole('button', { name: 'Sign up', exact: true }).click();
  await expect(main.getByRole('heading', { name: 'Account Verification' })).toBeVisible();
}

/** Signs up, proves the address with the mailed code and ends on the sign-in page, signed out. */
export async function signUpAndVerify(page, customer) {
  const main = page.getByRole('main');
  await signUp(page, customer);
  await main.getByLabel('Verification code').fill(await mailedCode(customer.email));
  await main.getByRole('button', { name: 'Continue' }).click();
  await expect(main.getByRole('heading', { name: 'Sign In' })).toBeVisible();
}

/** Sends the sign-in form of the page that is open. */
export async function sendPassword(page, { email, password }) {
  const form = page.getByRole('main').getByRole('group', { name: 'Password' });
  await form.getByLabel('E-Mail').fill(email);
  await form.getByRole('textbox', { name: 'Password' }).fill(password);
  await form.getByRole('button', { name: 'Sign in with password' }).click();
}

/** Answers the question about the terms that follows an account's first sign-in. */
export async function acceptTerms(page) {
  const main = page.getByRole('main');
  await expect(main.getByRole('heading', { name: 'Confirm the Terms of Service' })).toBeVisible();
  await main.getByRole('checkbox', { name: /I have read and agree/ }).check();
  await main.getByRole('button', { name: 'Confirm' }).click();
}

/** Signs out from the user menu and ends on the home page. */
export async function signOut(page) {
  await page.getByRole('button', { name: 'User menu' }).click();
  await page.getByRole('link', { name: 'Logout' }).click();
  await expect(page.getByRole('banner').getByRole('link', { name: 'Login' })).toBeVisible();
}
