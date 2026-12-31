import { newTaggedPigeon } from './org-firmware.js';
import { send } from './roles-people.js';
import { BOARD } from './roles-pigeon.js';
import { expect } from './test.js';

export const OTHER_BOARD = 'nrf9160dk/nrf9160/ns';

/**
 * Makes a flock, as whoever is signed in, with a pigeon tagged BOARD, one tagged OTHER_BOARD and
 * one with no board.
 */
export async function newTwoBoardFlock(page, name) {
  const { id } = (await send(page, 'POST', '/flocks', 201, { name })).json();
  return {
    id,
    address: `/flocks/${id}/pigeons`,
    fitting: await newTaggedPigeon(page, id, 'Pier 4 sign', BOARD),
    other: await newTaggedPigeon(page, id, 'Buoy 7 sign', OTHER_BOARD),
    untagged: await newTaggedPigeon(page, id, 'Slip 2 sign'),
  };
}

/** Saves a config for a flock that never had one. Returns its version. */
export async function saveFirstConfig(page, flock, config) {
  const saved = await send(page, 'PUT', `/flocks/${flock.id}/config`, 200,
    { target_config: config, config_version: 0 });
  return saved.json().config_version;
}

/** Waits until the pigeon has taken this version of its flock's config, as its owner reads it. */
export async function waitForFlockVersion(page, pigeon, version) {
  const id = pigeon.address.split('/').pop();
  await expect.poll(async () =>
    (await send(page, 'GET', `/pigeons/${id}/shadow`, 200)).json().flock_version,
  { message: "the version of the flock's config the pigeon took", timeout: 30_000 })
    .toBe(version);
}

/** On how many lines a control's label stands, and whether its text is cut off, as shown now. */
export function labelOf(control) {
  return control.evaluate((element) => {
    const TOLERANCE = 1;
    const rects = [];
    const texts = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
    while (texts.nextNode()) {
      if (!texts.currentNode.data.trim()) continue;
      const range = document.createRange();
      range.selectNodeContents(texts.currentNode);
      rects.push(...[...range.getClientRects()].filter((rect) => rect.width > 0));
    }
    rects.sort((a, b) => a.top - b.top);
    let lines = 0;
    let lineBottom = -Infinity;
    for (const rect of rects) {
      // Tight lines overlap a little, so a rectangle is placed by its middle.
      if ((rect.top + rect.bottom) / 2 > lineBottom) {
        lines += 1;
        lineBottom = rect.bottom;
      }
    }
    const cutOff = element.scrollWidth > element.clientWidth + TOLERANCE ||
      element.scrollHeight > element.clientHeight + TOLERANCE;
    return { lines, cutOff };
  });
}

/**
 * Registers a pigeon with a board from its flock's page and ends on the pigeon's own page.
 * Returns the address of that page, and the endpoint and token a customer copies for the device.
 */
export async function registerTaggedPigeon(page, name, board) {
  await page.getByRole('button', { name: 'Register Pigeon' }).click();
  const form = page.getByRole('dialog', { name: 'Register New Pigeon' });
  await form.getByPlaceholder('e.g., Sensor Node Alpha').fill(name);
  await form.getByPlaceholder('e.g., circuitdojo_feather/nrf9160/ns').fill(board);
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
  return { address: page.url(), endpoint, token };
}

/** The status the backend answers when the device asks to download its image. */
export async function downloadStatus({ endpoint, token }) {
  // The test stack serves the same address without TLS.
  const reply = await fetch(`${endpoint.replace(/^https:/, 'http:')}/firmware`, {
    headers: { authorization: `Bearer ${token}` },
  });
  await reply.arrayBuffer();
  return reply.status;
}
