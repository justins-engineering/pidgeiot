import { createHash, randomUUID } from 'node:crypto';
import { send } from './roles-people.js';
import { expect } from './test.js';

/** Makes a flock that belongs to the organization, as its owner who is signed in. */
export async function newOrganizationFlock(page, organization, name) {
  const { id } = (await send(page, 'POST', '/flocks', 201, { name })).json();
  await send(page, 'POST', `/flocks/${id}/transfer`, 200, { org_id: organization });
  return id;
}

/**
 * Uploads an image that no catalog holds yet to the flock, as whoever is signed in. Returns what
 * a config names it by, worked out from the bytes that were sent.
 */
export async function uploadNewImage(page, flock, version, board) {
  const route = `/flocks/${flock}/firmware?${new URLSearchParams({ version, board })}`;
  // Any bytes are an image to the backend.
  const content = `an image of ${version}, ${randomUUID()}`;
  await send(page, 'POST', route, 200, content);
  // send() writes the text as JSON, so the quotes around it are part of the image.
  const bytes = Buffer.from(JSON.stringify(content));
  return { version, size: bytes.length, sha256: sha256(bytes) };
}

/**
 * Registers a pigeon with a board in the flock, as whoever is signed in. Returns the address of
 * its page, and the endpoint and token that its device holds.
 */
export async function newTaggedPigeon(page, flock, name, board) {
  const made = await send(page, 'POST', '/flock/pigeons', 201, {
    flock_id: flock, name, board, connector: { Https: { endpoint: '', token: '' } },
  });
  const { id, connector } = made.json().pigeon;
  const { endpoint, token } = connector.Https;
  return { address: `/flocks/${flock}/pigeons/${id}`, endpoint, token };
}

/** The checksum of the image that the backend serves the device. */
export async function downloadedChecksum({ endpoint, token }) {
  // The test stack serves the same address without TLS.
  const reply = await fetch(`${endpoint.replace(/^https:/, 'http:')}/firmware`, {
    headers: { authorization: `Bearer ${token}` },
  });
  expect(reply.status, "the backend's answer to the device's download").toBe(200);
  return sha256(Buffer.from(await reply.arrayBuffer()));
}

function sha256(bytes) {
  return createHash('sha256').update(bytes).digest('hex');
}
