import { showOnly } from './access-card.js';
import { expectGoodLayout } from './layout.js';
import { waitUntilStill } from './org-visits.js';
import { untilAtRest } from './roles-organization.js';
import { send } from './roles-people.js';

/** Registers a pigeon in the flock, as whoever is signed in. Returns its id. */
export async function registerPigeon(page, flock, name) {
  const made = await send(page, 'POST', '/flock/pigeons', 201,
    { flock_id: flock, name, connector: { Https: { endpoint: '', token: '' } } });
  return made.json().pigeon.id;
}

/** The entries of the record on the organization's page that hold every one of these texts. */
export function entriesWith(page, ...texts) {
  return texts.reduce((entries, text) => entries.filter({ hasText: text }),
    page.getByRole('main').getByRole('listitem'));
}

/** Asks the page for older entries until it shows this one. */
export async function showOlderUntil(page, entry) {
  const older = page.getByRole('main').getByRole('button', { name: 'Show older' });
  while (await entry.count() === 0) await untilAtRest(page, () => older.click());
}

/**
 * The layout check of the card that holds the entries: on a phone other parts of this page are cut
 * off. A reload brings the rest of the page back.
 */
export async function keepsTheLayoutRules(page) {
  // The check wants a control to measure, and the card need not hold one.
  const rename = await page.getByRole('main').getByRole('button', { name: 'Rename' })
    .elementHandle();
  await showOnly(page.getByRole('main').locator('section section')
    .filter({ has: page.getByRole('listitem') }));
  await rename.evaluate((button) => button.setAttribute('data-test-shown', ''));
  // Hiding the rest starts transitions.
  await waitUntilStill(page);
  await expectGoodLayout(page);
}
