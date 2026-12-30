import { signUpAndSignIn } from './customer.js';

/** Opens a page by its address and waits until its buttons work. */
export async function openPage(page, address) {
  await page.goto(address);
  await page.waitForFunction(() => window.__pidgeiot_err?.boot === true);
}

/**
 * Waits until nothing on the page moves. Measured straight after a submit, a transition can be
 * listed as running and never report its end, and the layout check waits for that end.
 */
export async function waitUntilStill(page) {
  await page.waitForFunction(() => document.getAnimations().every((animation) =>
    animation.playState !== 'running' ||
    !Number.isFinite(animation.effect.getComputedTiming().endTime)));
}

/** Runs `visit` as a customer made for it, then signs the first customer back in. */
export async function asAnotherCustomer(page, visit) {
  const context = page.context();
  const cookies = await context.cookies();
  await context.clearCookies();
  await signUpAndSignIn(page);
  const result = await visit();
  await context.clearCookies();
  await context.addCookies(cookies);
  return result;
}
