import { expect } from './test.js';

const QUIET_MS = 500;

/**
 * Opens a page, waits until the app runs, brings every picture into view and waits until the page
 * asks for nothing more. Returns the page's own requests that got no good answer. The list goes on
 * filling after the return.
 */
export async function visit(page, path) {
  const unanswered = [];
  const pending = new Set();
  let lastChange = Date.now();

  page.on('request', (request) => {
    // The browser holds a video half loaded for 15 seconds, so nothing waits for one.
    if (request.resourceType() !== 'media') pending.add(request);
    lastChange = Date.now();
  });
  const settle = (request) => {
    pending.delete(request);
    lastChange = Date.now();
  };
  page.on('requestfinished', settle);
  page.on('requestfailed', (request) => {
    settle(request);
    // The browser gives a video up by itself.
    if (request.resourceType() === 'media') return;
    unanswered.push(`${request.failure()?.errorText} ${request.url()}`);
  });
  page.on('response', (response) => {
    const address = `${response.status()} ${response.url()}`;
    if (response.status() >= 400) unanswered.push(address);
    // The server answers for a file it does not have with 200 and a page.
    const type = response.headers()['content-type'] ?? '';
    if (response.request().resourceType() !== 'document' && type.startsWith('text/html')) {
      unanswered.push(`${address} is a page, not the file asked for`);
    }
  });

  await page.goto(path);
  // The heading arrives before the app does, so the heading alone proves little.
  await page.waitForFunction(() => window.__pidgeiot_err?.boot === true);

  // A picture further down is not asked for until it is near the screen.
  for (const picture of await page.getByRole('main').locator('img').all()) {
    await picture.scrollIntoViewIfNeeded();
    await expect.poll(() => picture.evaluate((image) => image.complete)).toBe(true);
  }
  await expect
    .poll(() => pending.size === 0 && Date.now() - lastChange >= QUIET_MS, {
      message: 'the page asks for nothing more',
    })
    .toBe(true);
  return unanswered;
}
