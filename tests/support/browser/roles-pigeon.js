import { untilAtRest } from './roles-organization.js';
import { become, send } from './roles-people.js';
import { openPage } from './signin-customer.js';
import { expect } from './test.js';

export const BOARD = 'esp32c6_devkitc/esp32c6/hpcore';

// The least that Zephyr writes for a build whose logs hold nothing.
const LOG_DICTIONARY = {
  version: 3,
  build_id: 'pier-1',
  target: { arch: 'riscv', bits: 32, little_endianness: true },
  log_subsys: { log_instances: {} },
  kconfigs: {},
  string_mappings: {},
  sections: {},
};

/** Makes a flock that belongs to the organization, as its owner who is signed in. */
async function newFlock(page, organization, name) {
  const { id } = (await send(page, 'POST', '/flocks', 201, { name })).json();
  await send(page, 'POST', `/flocks/${id}/transfer`, 200, { org_id: organization });
  return id;
}

/** Uploads an image for the board and returns what a config names it by. */
async function uploadImage(page, flock, version) {
  const route = `/flocks/${flock}/firmware?${new URLSearchParams({ version, board: BOARD })}`;
  // Any bytes are an image to the backend.
  const image = (await send(page, 'POST', route, 200, `an image of ${version}`)).json();
  return { version, size: image.size, sha256: image.sha256 };
}

/**
 * Makes a pigeon of the organization that has everything its page can show a control for: a second
 * flock to move to, an image of its own over one of its flock, an alert, a log dictionary and a
 * reported battery of 87. Whoever is signed in owns the organization.
 */
export async function newBusyPigeon(page, organization, name) {
  const flock = await newFlock(page, organization, 'Pier signs');
  await newFlock(page, organization, 'Harbour signs');
  const older = await uploadImage(page, flock, '1.0.0');
  const newer = await uploadImage(page, flock, '1.1.0');

  const made = await send(page, 'POST', '/flock/pigeons', 201, {
    flock_id: flock, name, board: BOARD, connector: { Https: { endpoint: '', token: '' } },
  });
  const { id, connector } = made.json().pigeon;
  await send(page, 'PUT', `/pigeons/${id}/shadow`, 200,
    { target_config: { telemetry_interval: 60, firmware: newer } });
  await send(page, 'PUT', `/flocks/${flock}/config`, 200,
    { target_config: { telemetry_interval: 300, firmware: older }, config_version: 0 });
  await send(page, 'PUT', `/pigeons/${id}/log-dictionary`, 200, LOG_DICTIONARY);
  await send(page, 'POST', `/pigeons/${id}/alerts`, 201, {
    name: 'Battery low',
    condition: { Threshold: { key: 'battery', comparator: 'Lt', value: 20 } },
    channel: { Email: { to: [] } },
  });

  const device = `${process.env.TEST_API_URL}/device/pigeons/${id}`;
  const reported = await fetch(`${device}/telemetry`, {
    method: 'POST',
    headers: {
      authorization: `Bearer ${connector.Https.token}`, 'content-type': 'application/json',
    },
    body: JSON.stringify({ battery: '87' }),
  });
  expect(reported.ok, 'the backend takes the report').toBe(true);

  await expect.poll(async () => {
    const shadow = (await send(page, 'GET', `/pigeons/${id}/shadow`, 200)).json();
    const latest = (await send(page, 'GET', `/pigeons/${id}/telemetry`, 200)).json();
    return [shadow.flock_version, JSON.stringify(latest).includes('battery')];
  }, { message: "the flock's config and the report arrive", timeout: 30_000 }).toEqual([1, true]);
  return { id, address: `/flocks/${flock}/pigeons/${id}`, firmware: newer };
}

/** Opens the pigeon's page as someone and waits until it has all it asked for. */
export async function openPigeon(page, person, pigeon) {
  await become(page, person);
  await untilAtRest(page, () => openPage(page, pigeon.address));
}
