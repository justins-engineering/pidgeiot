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
