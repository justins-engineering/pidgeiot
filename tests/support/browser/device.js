import { expect } from './test.js';

/** The device endpoint that createPigeon copied last, read from the customer's clipboard. */
export function copiedEndpoint(page) {
  return page.evaluate(() => navigator.clipboard.readText());
}

/** A device that holds only what its owner copied into it: the pigeon's endpoint and its token. */
export function device({ endpoint, token }) {
  expect(endpoint, 'the device endpoint is an https address').toMatch(/^https:\/\//);
  // The test stack serves the same address without TLS.
  const shadow = `${endpoint.replace(/^https:/, 'http:')}/shadow`;
  const send = async (options = {}) => {
    const reply = await fetch(shadow, {
      ...options,
      headers: { ...options.headers, authorization: `Bearer ${token}` },
    });
    expect(reply.status, `the device's ${options.method ?? 'GET'} of its shadow`).toBe(200);
    const body = await reply.json();
    // Both configs arrive as text that holds JSON.
    return {
      ...body,
      target_config: JSON.parse(body.target_config),
      current_config: JSON.parse(body.current_config),
    };
  };
  return {
    readShadow: () => send(),
    reportShadow: (currentConfig, currentVersion) => send({
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ current_config: currentConfig, current_version: currentVersion }),
    }),
  };
}
