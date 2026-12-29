// Set-up for the page tests: people, organizations and pigeons on the local stack, and the
// checks every page gets.
import { test as base, expect } from "@playwright/test";
import { randomUUID } from "node:crypto";
import pg from "pg";

const KRATOS = "http://localhost:4433";
const KRATOS_ADMIN = "http://127.0.0.1:4434";
const API = "http://localhost:8787";
const ORIGIN = "http://localhost:4455";
const STORE = "postgres://kratos:secret@127.0.0.1:5432/dovecote";
const LOCAL = new Set(["localhost", "127.0.0.1"]);

async function send(url, { method = "GET", cookie, body } = {}) {
  const headers = { Accept: "application/json", Origin: ORIGIN };
  if (cookie) headers.Cookie = cookie;
  if (body) headers["Content-Type"] = "application/json";
  const response = await fetch(url, { method, headers, body: body && JSON.stringify(body) });
  const text = await response.text();
  if (!response.ok) throw new Error(`set-up was refused: ${response.status} ${text}`);
  return { response, json: text.startsWith("{") || text.startsWith("[") ? JSON.parse(text) : null };
}

/** Runs one statement on the dev store. */
export async function sql(statement, values) {
  const client = new pg.Client(STORE);
  await client.connect();
  try {
    return (await client.query(statement, values)).rows;
  } finally {
    await client.end();
  }
}

/** Makes a verified account that has accepted the terms, signed in for `call`. */
export async function newPerson(label) {
  const email = `${label}-${randomUUID()}@example.com`;
  const password = `Aa1-${randomUUID()}`;
  const { json: identity } = await send(`${KRATOS_ADMIN}/admin/identities`, {
    method: "POST",
    body: {
      schema_id: "user",
      traits: { email },
      credentials: { password: { config: { password } } },
      verifiable_addresses: [{ value: email, verified: true, via: "email", status: "completed" }],
    },
  });
  const { response, json: form } = await send(`${KRATOS}/self-service/login/browser`);
  const csrf = form.ui.nodes.find((node) => node.attributes.name === "csrf_token");
  const { response: signedIn } = await send(form.ui.action, {
    method: "POST",
    cookie: cookies(response),
    body: {
      method: "password",
      identifier: email,
      password,
      csrf_token: csrf.attributes.value,
    },
  });
  const cookie = cookies(signedIn);
  const call = async (method, path, body) =>
    (await send(API + path, { method, cookie, body })).json;
  await call("POST", "/account/terms");
  return { id: identity.id, email, password, call };
}

function cookies(response) {
  return response.headers
    .getSetCookie()
    .map((cookie) => cookie.split(";")[0])
    .join("; ");
}

/** Makes an organization that `founder` owns, on a granted plan with room for its people. */
export async function newOrg(founder, name) {
  const { id } = await founder.call("POST", "/orgs", { name });
  await sql("UPDATE organizations SET comp_plan = 'growth' WHERE id = $1", [id]);
  return id;
}

/** Gives `person` a role in the organization, whether or not they had one. */
export async function setRole(orgId, person, role) {
  await sql(
    `INSERT INTO organization_members (org_id, user_id, role, email) VALUES ($1, $2, $3, $4)
     ON CONFLICT (org_id, user_id) DO UPDATE SET role = EXCLUDED.role`,
    [orgId, person.id, role, person.email],
  );
}

/** Makes a flock in the organization, with one HTTPS pigeon. */
export async function newPigeon(manager, orgId, name) {
  const flock = await manager.call("POST", "/flocks", { name: "Depot" });
  await manager.call("POST", `/flocks/${flock.id}/transfer`, { org_id: orgId });
  const { pigeon } = await manager.call("POST", "/flock/pigeons", {
    flock_id: flock.id,
    name,
    connector: { Https: { endpoint: "", token: "" } },
  });
  return { id: pigeon.id, flock: flock.id };
}

/** Signs `person` in through the sign-in page and waits for the dashboard. */
export async function signIn(page, person) {
  await page.goto("/login/");
  const form = page.getByRole("group", { name: "Password" });
  await form.getByRole("textbox", { name: "E-Mail" }).fill(person.email);
  await form.getByRole("textbox", { name: "Password" }).fill(person.password);
  await form.getByRole("button", { name: "Sign in with password" }).click();
  await page.waitForURL(/\/dashboard\/?$/);
}

/** A test whose browser reaches nothing but this machine. */
export const test = base.extend({
  page: async ({ page }, use) => {
    const outside = [];
    await page.route(
      (url) => /^https?:$/.test(url.protocol) && !LOCAL.has(url.hostname),
      (route) => {
        outside.push(route.request().url());
        return route.abort();
      },
    );
    await use(page);
    expect(outside, "requests to a host that is not local").toEqual([]);
  },
});

/** Checks the four layout rules on what the page shows now. */
export async function expectSoundLayout(page) {
  const faults = await page.evaluate(() => {
    const found = [];
    const root = document.documentElement;
    if (root.scrollWidth > root.clientWidth) {
      found.push(`the page scrolls sideways: ${root.scrollWidth} in ${root.clientWidth}`);
    }
    for (const control of document.querySelectorAll("button, .btn, .badge")) {
      const box = control.getBoundingClientRect();
      const style = getComputedStyle(control);
      if (!box.width || style.visibility === "hidden") continue;
      const label = control.textContent.trim() || control.title;
      const cut = control.scrollWidth > control.clientWidth + 1;
      if (cut) found.push(`cut off: ${label}`);

      const card = control.parentElement.closest(".rounded-box, .card, .modal-box");
      // What a table scrolls to is inside its card once scrolled to.
      const scrolls = control.closest(".overflow-x-auto");
      if (card && !(scrolls && card.contains(scrolls))) {
        const around = card.getBoundingClientRect();
        const inside =
          box.left >= around.left - 1 &&
          box.right <= around.right + 1 &&
          box.top >= around.top - 1 &&
          box.bottom <= around.bottom + 1;
        if (!inside) found.push(`outside its card: ${label}`);
      }

      if (control.matches("button, .btn")) {
        const lines = new Set();
        const words = document.createTreeWalker(control, NodeFilter.SHOW_TEXT);
        while (words.nextNode()) {
          if (!words.currentNode.data.trim()) continue;
          const range = document.createRange();
          range.selectNodeContents(words.currentNode);
          for (const line of range.getClientRects()) lines.add(Math.round(line.top));
        }
        if (lines.size > 1) found.push(`wraps: ${label}`);
      }
    }
    return found;
  });
  expect(faults, "layout faults").toEqual([]);
}

export { expect };
