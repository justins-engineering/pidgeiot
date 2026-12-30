/**
 * Opens a page and waits until the app has started and asks for nothing more. Returns the page's
 * own requests that got no good answer. The list goes on filling after the return.
 */
export async function openDocs(page, path) {
  const refused = [];
  page.on('requestfailed', (request) => {
    refused.push(`${request.failure()?.errorText} ${request.url()}`);
  });
  page.on('response', (response) => {
    const address = `${response.status()} ${response.url()}`;
    if (response.status() >= 400) refused.push(address);
    // The server answers for a file it does not have with 200 and a page.
    const type = response.headers()['content-type'] ?? '';
    if (response.request().resourceType() !== 'document' && type.startsWith('text/html')) {
      refused.push(`${address} is a page, not the file asked for`);
    }
  });
  await page.goto(path);
  // The page arrives with its text in place. The app marks its root when it takes the page over,
  // and only then asks for more.
  await page.locator('#main[data-dioxus-id]').waitFor();
  await page.waitForLoadState('networkidle');
  return refused;
}
