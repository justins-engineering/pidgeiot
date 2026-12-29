import { expect, test as base } from '@playwright/test';

// Every test imports from here, never from Playwright, so that none can reach another machine.
// A test never calls request.newContext(): the guards below do not see it. check-specs.js fails the
// run on it, and on page.request and context.request, since a test asks through `request`.
//
// Not reported: a WebSocket opened by a worker, and any request of a shared worker, since
// Playwright shows neither. The resolver switch in playwright.config.js still refuses them, but
// the test passes.

const LOCAL_HOSTS = ['localhost', '127.0.0.1', '[::1]'];
const NETWORK = ['http:', 'https:', 'ws:', 'wss:'];

// The hosts the running test tried to reach. A worker runs one test at a time.
let outside = new Set();

// data: and blob: addresses have no host and stay in the browser.
function isOutside(url) {
  return NETWORK.includes(url.protocol) && !LOCAL_HOSTS.includes(url.hostname);
}

function refuseOutside(url) {
  if (!isOutside(url)) return;
  outside.add(url.host);
  throw new Error(`Refused a request to ${url.host}: it is not on this machine`);
}

// Node follows a redirect without asking again, so the test gets the redirect itself.
const nodeFetch = globalThis.fetch;
globalThis.fetch = async (target, options) => {
  refuseOutside(new URL(target instanceof Request ? target.url : target));
  return nodeFetch(target, { ...options, redirect: 'manual' });
};

// Changes the object itself, so that no other name for it goes around the guard.
function guardRequests(api, baseURL) {
  for (const method of ['delete', 'fetch', 'get', 'head', 'patch', 'post', 'put']) {
    const send = api[method].bind(api);
    api[method] = async (target, options) => {
      refuseOutside(new URL(typeof target === 'string' ? target : target.url(), baseURL));
      return send(target, { ...options, maxRedirects: 0 });
    };
  }
}

export const test = base.extend({
  stayOnThisMachine: [async ({ context, baseURL }, use) => {
    const hosts = outside;
    // Every page of the context has this same object as its page.request.
    guardRequests(context.request, baseURL);
    // Playwright continues a redirected request without a route; this event still reports it.
    context.on('request', (request) => {
      const url = new URL(request.url());
      if (isOutside(url)) hosts.add(url.host);
    });
    await context.route(isOutside, async (route) => {
      hosts.add(new URL(route.request().url()).host);
      await route.abort();
    });
    await context.routeWebSocket(isOutside, async (socket) => {
      hosts.add(new URL(socket.url()).host);
      await socket.close();
    });

    await use();

    outside = new Set();
    expect([...hosts], 'hosts outside this machine that the test tried to reach').toEqual([]);
  }, { auto: true }],

  request: async ({ request, baseURL }, use) => {
    guardRequests(request, baseURL);
    await use(request);
  },
});

export { expect };
