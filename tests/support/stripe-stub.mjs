// Stands in for Stripe in a test run. Every reply is written by hand from Stripe's public API
// pages; stub-replies.md names the page behind each one and what the stub leaves out.
import { createServer } from "node:http";

const port = Number(process.env.TEST_STRIPE_STUB_PORT);
const secretKey = process.env.TEST_STRIPE_SECRET_KEY;
if (!Number.isInteger(port) || port < 1 || port > 65535 || !secretKey) {
  console.error("stripe-stub: set TEST_STRIPE_STUB_PORT and TEST_STRIPE_SECRET_KEY");
  process.exit(2);
}
const pageBase = `http://localhost:${port}`;

const customers = new Map();
const taxIds = new Map();
const pricesByKey = new Map();
const meters = new Map();
const checkoutSessions = new Map();
const portalSessions = new Map();
const subscriptions = new Map();
const received = [];
const queued = [];

/** An answer that ends the request early, thrown from anywhere in a handler. */
class Refusal extends Error {
  constructor(status, error) {
    super(error.message);
    this.status = status;
    this.body = { error };
  }
}

const invalid = (status, message, extra = {}) =>
  new Refusal(status, { type: "invalid_request_error", message, ...extra });

// Not a type Stripe has, so a test cannot mistake it for one of Stripe's own refusals.
const noReply = (what) =>
  new Refusal(501, { type: "stub_has_no_reply", message: `The stub has no reply for ${what}` });

const missing = (status, what, id, param) =>
  invalid(status, `No such ${what}: '${id}'`, { code: "resource_missing", param });

const now = () => Math.floor(Date.now() / 1000);
const newId = (prefix) => prefix + crypto.randomUUID().replaceAll("-", "").slice(0, 24);
const isObject = (value) => value !== null && typeof value === "object" && !Array.isArray(value);
const newestFirst = (map) => [...map.values()].reverse();

/** Reads `a[b][0]=c` and `a[]=c` into nested objects; list positions become plain keys. */
function parseForm(text) {
  const root = Object.create(null);
  for (const [name, value] of new URLSearchParams(text)) {
    const keys = name.replaceAll("]", "").split("[");
    const last = keys.pop();
    let node = root;
    for (const key of keys) {
      node[key] ??= Object.create(null);
      node = node[key];
      if (!isObject(node)) throw invalid(400, `Invalid parameter: ${name}`, { param: name });
    }
    node[last === "" ? Object.keys(node).length : last] = value;
  }
  return root;
}

const listOf = (value) => (isObject(value) ? Object.values(value) : []);

function requireParam(params, name) {
  if (!params[name]) {
    throw invalid(400, `Missing required param: ${name}.`, {
      code: "parameter_missing",
      param: name,
    });
  }
  return params[name];
}

function find(map, id, what) {
  const found = map.get(id);
  if (!found) throw missing(404, what, id, "id");
  return found;
}

function requireCustomer(params, name = "customer") {
  const id = requireParam(params, name);
  if (!customers.has(id)) throw missing(400, "customer", id, name);
  return id;
}

/** Refuses a query the stub would otherwise ignore, which would answer the wrong question. */
function onlyQuery(query, allowed) {
  for (const name of Object.keys(query)) {
    if (!allowed.includes(name)) throw noReply(`the query parameter ${name}`);
  }
}

function mergeMetadata(target, change) {
  if (change === "") {
    target.metadata = {};
    return;
  }
  if (!isObject(change)) return;
  for (const [key, value] of Object.entries(change)) {
    if (value === "") delete target.metadata[key];
    else target.metadata[key] = value;
  }
}

function listReply(url, all, query) {
  const limit = Number(query.limit ?? 10);
  if (!Number.isInteger(limit) || limit < 1 || limit > 100) {
    throw invalid(400, "limit must be between 1 and 100", { param: "limit" });
  }
  return { object: "list", url, has_more: all.length > limit, data: all.slice(0, limit) };
}

function newCustomer() {
  return {
    id: newId("cus_"),
    object: "customer",
    address: null,
    balance: 0,
    created: now(),
    currency: null,
    default_source: null,
    delinquent: false,
    description: null,
    email: null,
    invoice_prefix: newId("").slice(0, 8).toUpperCase(),
    invoice_settings: {
      custom_fields: null,
      default_payment_method: null,
      footer: null,
      rendering_options: null,
    },
    livemode: false,
    metadata: {},
    name: null,
    next_invoice_sequence: 1,
    phone: null,
    preferred_locales: [],
    shipping: null,
    tax_exempt: "none",
    test_clock: null,
  };
}

function changeCustomer(customer, body) {
  for (const name of ["name", "email", "description", "phone"]) {
    if (typeof body[name] === "string") customer[name] = body[name] || null;
  }
  mergeMetadata(customer, body.metadata);
  return customer;
}

function retrieveCustomer({ id, query }) {
  onlyQuery(query, ["expand"]);
  const customer = find(customers, id, "customer");
  const expand = listOf(query.expand);
  const other = expand.find((name) => name !== "tax_ids");
  if (other !== undefined) throw noReply(`expand[]=${other}`);
  // Stripe leaves tax_ids out unless the request asks for it.
  if (expand.length === 0) return customer;
  const data = newestFirst(taxIds).filter((taxId) => taxId.customer === id);
  const url = `/v1/customers/${id}/tax_ids`;
  return { ...customer, tax_ids: { object: "list", data, has_more: false, url } };
}

function createTaxId({ body }) {
  const type = requireParam(body, "type");
  const value = requireParam(body, "value");
  const owner = { type: body.owner?.type ?? "self" };
  if (owner.type === "customer") owner.customer = requireCustomer(body.owner);
  else if (owner.type !== "self") throw noReply(`a tax ID owned by ${owner.type}`);
  const taxId = {
    id: newId("txi_"),
    object: "tax_id",
    // An eu_vat number starts with its country; every other type does.
    country: (type === "eu_vat" ? value : type).slice(0, 2).toUpperCase(),
    created: now(),
    customer: owner.customer ?? null,
    livemode: false,
    type,
    value,
    verification: null,
    owner,
  };
  taxIds.set(taxId.id, taxId);
  return taxId;
}

function deleteTaxId({ id }) {
  find(taxIds, id, "tax_id");
  taxIds.delete(id);
  return { id, object: "tax_id", deleted: true };
}

function newMeter(eventName) {
  const meter = {
    id: newId("mtr_test_"),
    object: "billing.meter",
    created: now(),
    customer_mapping: { type: "by_id", event_payload_key: "stripe_customer_id" },
    default_aggregation: { formula: "sum" },
    display_name: eventName,
    event_name: eventName,
    event_time_window: null,
    livemode: false,
    status: "active",
    status_transitions: { deactivated_at: null },
    updated: now(),
    value_settings: { event_payload_key: "value" },
  };
  meters.set(meter.id, meter);
  return meter;
}

function newPrice(lookupKey) {
  // Stripe gives a meter to a metered price only. The key is all the stub has to go by.
  const metered = lookupKey !== null && lookupKey.includes("overage");
  return {
    id: newId("price_"),
    object: "price",
    active: true,
    billing_scheme: "per_unit",
    created: now(),
    currency: "usd",
    custom_unit_amount: null,
    livemode: false,
    lookup_key: lookupKey,
    metadata: {},
    nickname: null,
    product: newId("prod_"),
    recurring: {
      interval: "month",
      interval_count: 1,
      meter: metered ? newMeter(lookupKey.replaceAll("-", "_")).id : null,
      trial_period_days: null,
      usage_type: metered ? "metered" : "licensed",
    },
    tax_behavior: "unspecified",
    tiers_mode: null,
    transform_quantity: null,
    type: "recurring",
    unit_amount: 1000,
    unit_amount_decimal: "1000",
  };
}

/** The one price behind a lookup key: made when first asked for, the same one ever after. */
function priceFor(lookupKey) {
  if (!pricesByKey.has(lookupKey)) pricesByKey.set(lookupKey, newPrice(lookupKey));
  return pricesByKey.get(lookupKey);
}

function priceById(id, param) {
  const price = [...pricesByKey.values()].find((known) => known.id === id);
  if (!price) throw missing(400, "price", id, param);
  return price;
}

function listPrices({ query }) {
  onlyQuery(query, ["active", "lookup_keys", "limit"]);
  const keys = [...new Set(listOf(query.lookup_keys))];
  if (keys.length === 0) throw noReply("a list of prices without lookup_keys[]");
  if (keys.length > 10) {
    throw invalid(400, "You can specify up to 10 lookup_keys", { param: "lookup_keys" });
  }
  return listReply("/v1/prices", query.active === "false" ? [] : keys.map(priceFor), query);
}

function createCheckoutSession({ body }) {
  const mode = requireParam(body, "mode");
  const successUrl = requireParam(body, "success_url");
  requireParam(body, "line_items");
  for (const [at, item] of Object.entries(body.line_items)) {
    priceById(item.price, `line_items[${at}][price]`);
  }
  const customer = body.customer === undefined ? null : requireCustomer(body);
  const id = newId("cs_test_");
  const created = now();
  const session = {
    id,
    object: "checkout.session",
    after_expiration: null,
    allow_promotion_codes: null,
    // The stub's prices are made up, so it states no total.
    amount_subtotal: null,
    amount_total: null,
    automatic_tax: {
      enabled: body.automatic_tax?.enabled === "true",
      liability: null,
      status: null,
    },
    billing_address_collection: body.billing_address_collection ?? null,
    cancel_url: body.cancel_url ?? null,
    client_reference_id: body.client_reference_id ?? null,
    collected_information: null,
    consent: null,
    consent_collection: null,
    created,
    currency: "usd",
    custom_fields: [],
    custom_text: { shipping_address: null, submit: null },
    customer,
    customer_creation: mode === "subscription" ? null : "if_required",
    customer_details: null,
    customer_email: body.customer_email ?? null,
    expires_at: Number(body.expires_at ?? created + 24 * 60 * 60),
    invoice: null,
    invoice_creation: {
      enabled: false,
      invoice_data: {
        account_tax_ids: null,
        custom_fields: null,
        description: null,
        footer: null,
        issuer: null,
        metadata: {},
        rendering_options: null,
      },
    },
    livemode: false,
    locale: null,
    metadata: {},
    mode,
    payment_intent: null,
    payment_link: null,
    payment_method_collection: "always",
    payment_method_options: {},
    payment_method_types: ["card"],
    payment_status: "unpaid",
    phone_number_collection: { enabled: false },
    recovered_from: null,
    setup_intent: null,
    shipping_address_collection: null,
    shipping_cost: null,
    shipping_options: [],
    status: "open",
    submit_type: null,
    subscription: null,
    success_url: successUrl,
    total_details: { amount_discount: 0, amount_shipping: 0, amount_tax: 0 },
    return_url: null,
    ui_mode: "hosted_page",
    url: `${pageBase}/checkout/${id}`,
  };
  mergeMetadata(session, body.metadata);
  checkoutSessions.set(id, session);
  return session;
}

function listCheckoutSessions({ query }) {
  onlyQuery(query, ["customer", "status", "limit"]);
  const matching = newestFirst(checkoutSessions).filter(
    (session) =>
      (query.customer === undefined || session.customer === query.customer) &&
      (query.status === undefined || session.status === query.status),
  );
  return listReply("/v1/checkout/sessions", matching, query);
}

function expireCheckoutSession({ id }) {
  const session = find(checkoutSessions, id, "checkout.session");
  if (session.status !== "open") {
    throw invalid(400, `Only an open Checkout Session can be expired; this is ${session.status}.`);
  }
  session.status = "expired";
  session.url = null;
  return session;
}

/** A subscription item still carries its price in the older `plan` shape as well. */
function planOf(price) {
  return {
    id: price.id,
    object: "plan",
    active: price.active,
    amount: price.unit_amount,
    amount_decimal: price.unit_amount_decimal,
    billing_scheme: price.billing_scheme,
    created: price.created,
    currency: price.currency,
    discounts: null,
    interval: price.recurring.interval,
    interval_count: price.recurring.interval_count,
    livemode: false,
    metadata: price.metadata,
    nickname: price.nickname,
    product: price.product,
    tiers_mode: price.tiers_mode,
    transform_usage: null,
    trial_period_days: price.recurring.trial_period_days,
    usage_type: price.recurring.usage_type,
  };
}

function newItem(subscription, price, start, end) {
  return {
    id: newId("si_"),
    object: "subscription_item",
    created: now(),
    current_period_end: end,
    current_period_start: start,
    current_trial: null,
    metadata: {},
    plan: planOf(price),
    price,
    quantity: 1,
    subscription,
    tax_rates: [],
  };
}

function newSubscription(id) {
  const start = now();
  return {
    id,
    object: "subscription",
    application: null,
    application_fee_percent: null,
    automatic_tax: { enabled: false, liability: null },
    billing_cycle_anchor: start,
    cancel_at: null,
    cancel_at_period_end: false,
    canceled_at: null,
    cancellation_details: { comment: null, feedback: null, reason: null },
    collection_method: "charge_automatically",
    created: start,
    currency: "usd",
    customer: null,
    days_until_due: null,
    default_payment_method: null,
    default_source: null,
    default_tax_rates: [],
    description: null,
    discounts: null,
    ended_at: null,
    invoice_settings: { issuer: { type: "self" } },
    items: null,
    latest_invoice: newId("in_"),
    livemode: false,
    metadata: {},
    next_pending_invoice_item_invoice: null,
    on_behalf_of: null,
    pause_collection: null,
    payment_settings: {
      payment_method_options: null,
      payment_method_types: null,
      save_default_payment_method: "off",
    },
    pending_invoice_item_interval: null,
    pending_setup_intent: null,
    pending_update: null,
    schedule: null,
    start_date: start,
    status: "active",
    test_clock: null,
    transfer_data: null,
    trial_end: null,
    trial_settings: {
      end_behavior: { missing_payment_method: "create_invoice", billing_cycle_anchor: "now" },
    },
    trial_start: null,
  };
}

function itemList(id, data) {
  const url = `/v1/subscription_items?subscription=${id}`;
  return { object: "list", data, has_more: false, total_count: data.length, url };
}

function changeSubscription({ id, body }) {
  const stored = find(subscriptions, id, "subscription");
  // Changed on a copy, so a refusal halfway leaves the stored one as it was.
  const changed = structuredClone(stored);
  const items = changed.items.data;
  for (const [at, change] of Object.entries(body.items ?? {})) {
    let item = items.find((known) => known.id === change.id);
    if (change.id !== undefined && !item) {
      throw missing(400, "subscription_item", change.id, `items[${at}][id]`);
    }
    if (change.deleted === "true") {
      if (!item) throw invalid(400, "items[id] is needed to delete an item");
      items.splice(items.indexOf(item), 1);
      continue;
    }
    if (!item) {
      const price = priceById(requireParam(change, "price"), `items[${at}][price]`);
      const { current_period_start: start, current_period_end: end } = stored.items.data[0];
      item = newItem(id, price, start, end);
      items.push(item);
    } else if (change.price !== undefined) {
      item.price = priceById(change.price, `items[${at}][price]`);
      item.plan = planOf(item.price);
      item.quantity = 1;
    }
    if (change.quantity !== undefined) item.quantity = Number(change.quantity);
    mergeMetadata(item, change.metadata);
  }
  changed.items = itemList(id, items);
  if (body.automatic_tax?.enabled !== undefined) {
    changed.automatic_tax.enabled = body.automatic_tax.enabled === "true";
  }
  if (body.cancel_at_period_end !== undefined) {
    changed.cancel_at_period_end = body.cancel_at_period_end === "true";
  }
  mergeMetadata(changed, body.metadata);
  subscriptions.set(id, changed);
  return changed;
}

function hasStatus(subscription, wanted) {
  if (wanted === undefined) return subscription.status !== "canceled";
  if (wanted === "all") return true;
  if (wanted === "ended") return ["canceled", "incomplete_expired"].includes(subscription.status);
  return subscription.status === wanted;
}

function listSubscriptions({ query }) {
  onlyQuery(query, ["customer", "status", "limit"]);
  const matching = newestFirst(subscriptions).filter(
    (subscription) =>
      (query.customer === undefined || subscription.customer === query.customer) &&
      hasStatus(subscription, query.status),
  );
  return listReply("/v1/subscriptions", matching, query);
}

function createPortalSession({ body }) {
  const customer = requireCustomer(body);
  const id = newId("bps_");
  const session = {
    id,
    object: "billing_portal.session",
    configuration: newId("bpc_"),
    created: now(),
    customer,
    flow: null,
    livemode: false,
    locale: null,
    on_behalf_of: null,
    return_url: body.return_url ?? null,
    url: `${pageBase}/portal/${id}`,
  };
  portalSessions.set(id, session);
  return session;
}

function createMeterEvent({ body }) {
  const eventName = requireParam(body, "event_name");
  const payload = requireParam(body, "payload");
  return {
    object: "billing.meter_event",
    created: now(),
    event_name: eventName,
    identifier: body.identifier ?? crypto.randomUUID(),
    livemode: false,
    payload,
    timestamp: Number(body.timestamp ?? now()),
  };
}

function plainRetrieve(map, what) {
  return ({ id, query }) => {
    onlyQuery(query, []);
    return find(map, id, what);
  };
}

const stripeRoutes = [
  ["POST", "/v1/customers", ({ body }) => {
    const customer = changeCustomer(newCustomer(), body);
    customers.set(customer.id, customer);
    return customer;
  }],
  ["GET", "/v1/customers/{id}", retrieveCustomer],
  ["POST", "/v1/customers/{id}", ({ id, body }) =>
    changeCustomer(find(customers, id, "customer"), body)],
  ["POST", "/v1/tax_ids", createTaxId],
  ["DELETE", "/v1/tax_ids/{id}", deleteTaxId],
  ["GET", "/v1/prices", listPrices],
  ["GET", "/v1/checkout/sessions", listCheckoutSessions],
  ["POST", "/v1/checkout/sessions", createCheckoutSession],
  ["POST", "/v1/checkout/sessions/{id}/expire", expireCheckoutSession],
  ["GET", "/v1/subscriptions", listSubscriptions],
  ["GET", "/v1/subscriptions/{id}", plainRetrieve(subscriptions, "subscription")],
  ["POST", "/v1/subscriptions/{id}", changeSubscription],
  ["POST", "/v1/billing_portal/sessions", createPortalSession],
  ["GET", "/v1/billing/meters/{id}", plainRetrieve(meters, "billing.meter")],
  ["POST", "/v1/billing/meter_events", createMeterEvent],
].map(([method, path, handle]) => {
  const pattern = new RegExp(`^${path.replace("{id}", "(?<id>[^/]+)")}$`);
  return { method, pattern, handle };
});

/** Looks in the text as sent and as decoded, so a test can name an address with an @ in it. */
function holds({ path, query, body }, text) {
  return [path, query, body].some((part) => {
    if (part.includes(text)) return true;
    try {
      return decodeURIComponent(part.replaceAll("+", " ")).includes(text);
    } catch {
      return false;
    }
  });
}

function answerStripe(request, authorization) {
  received.push(request);
  if (authorization !== `Bearer ${secretKey}`) {
    throw invalid(401, "Invalid API Key provided");
  }
  const { method, path, query, body } = request;
  const at = queued.findIndex(
    (reply) => reply.method === method && reply.path === path && holds(request, reply.contains),
  );
  if (at !== -1) {
    const [reply] = queued.splice(at, 1);
    return { status: reply.status, body: reply.body };
  }
  for (const route of stripeRoutes) {
    const match = route.method === method && route.pattern.exec(path);
    if (!match) continue;
    const id = match.groups?.id;
    return {
      status: 200,
      body: route.handle({ id, query: parseForm(query), body: parseForm(body) }),
    };
  }
  throw noReply(`${method} ${path}`);
}

const wrongUse = (message, status = 400) =>
  new Refusal(status, { type: "stub_used_wrongly", message });

function parseJson(text) {
  try {
    const value = JSON.parse(text);
    if (isObject(value)) return value;
  } catch {
    // Falls through to the same refusal as JSON that is not an object.
  }
  throw wrongUse("The body must be a JSON object");
}

function queueReply(text) {
  const { method, path, contains, status, body } = parseJson(text);
  if (typeof method !== "string" || typeof path !== "string" || !path.startsWith("/v1/")) {
    throw wrongUse("method and a path under /v1/ are required");
  }
  if (typeof contains !== "string" || contains === "") {
    throw wrongUse("contains is required: tests share the stub");
  }
  if (!Number.isInteger(status) || status < 200 || status > 599 || body === undefined) {
    throw wrongUse("status, from 200 to 599, and body are required");
  }
  queued.push({ method: method.toUpperCase(), path, contains, status, body });
  return { ok: true };
}

function recordedRequests(query) {
  const contains = new URLSearchParams(query).get("contains");
  if (!contains) throw wrongUse("contains is required: tests share the stub");
  return received.filter((request) => holds(request, contains));
}

/** Fills what the test leaves out with what Stripe's page shows, down to each item's price. */
function storeSubscription(id, text) {
  const given = parseJson(text);
  if (typeof given.customer !== "string") throw wrongUse("customer is required");
  const givenItems = given.items?.data;
  if (!Array.isArray(givenItems) || givenItems.length === 0) {
    throw wrongUse("items.data needs at least one item");
  }
  const start = now();
  const items = givenItems.map((item) => {
    const lookupKey = item?.price?.lookup_key ?? null;
    if (lookupKey === null && typeof item?.price?.id !== "string") {
      throw wrongUse("each item needs price.lookup_key or price.id");
    }
    const base = lookupKey === null ? newPrice(null) : priceFor(lookupKey);
    const price = { ...base, ...item.price };
    const filled = newItem(id, price, start, start + 30 * 24 * 60 * 60);
    return { ...filled, ...item, price, subscription: id };
  });
  const subscription = { ...newSubscription(id), ...given, id, items: itemList(id, items) };
  subscriptions.set(id, subscription);
  return subscription;
}

function answerTest({ method, path, query, body }) {
  if (method === "GET" && path === "/_stub/health") return { ok: true };
  if (method === "POST" && path === "/_stub/replies") return queueReply(body);
  if (method === "GET" && path === "/_stub/requests") return recordedRequests(query);
  const subscription = /^\/_stub\/subscriptions\/([^/]+)$/.exec(path);
  if (method === "PUT" && subscription) return storeSubscription(subscription[1], body);
  throw wrongUse(`No such call: ${method} ${path}`, 404);
}

/** The page a browser lands on in place of Stripe's, so it never leaves the machine. */
function answerPage({ method, path }) {
  const [, kind, id] = /^\/(checkout|portal)\/([^/]+)$/.exec(path) ?? [];
  const known = kind === "checkout" ? checkoutSessions : portalSessions;
  if (method !== "GET" || !known.has(id)) throw wrongUse(`No such page: ${method} ${path}`, 404);
  const title = kind === "checkout" ? "Stripe stub: checkout" : "Stripe stub: billing portal";
  return `<!doctype html><html lang="en"><title>${title}</title><h1>${title}</h1>
<p>This is the test stack's stand-in for Stripe. Nothing is charged here.</p></html>
`;
}

function answer(request, authorization) {
  if (request.path.startsWith("/v1/")) return answerStripe(request, authorization);
  if (request.path.startsWith("/_stub/")) return { status: 200, body: answerTest(request) };
  return { status: 200, body: answerPage(request), type: "text/html; charset=utf-8" };
}

const server = createServer(async (incoming, outgoing) => {
  let reply;
  try {
    const chunks = [];
    for await (const chunk of incoming) chunks.push(chunk);
    const [path, ...rest] = incoming.url.split("?");
    const request = {
      method: incoming.method,
      path,
      query: rest.join("?"),
      body: Buffer.concat(chunks).toString("utf8"),
    };
    reply = answer(request, incoming.headers.authorization);
  } catch (error) {
    if (!(error instanceof Refusal)) console.error(error);
    reply = error instanceof Refusal
      ? error
      : { status: 500, body: { error: { type: "stub_failed", message: String(error) } } };
  }
  outgoing.writeHead(reply.status, { "content-type": reply.type ?? "application/json" });
  // A queued text goes out as it is, which lets a test send a reply that is not JSON.
  outgoing.end(typeof reply.body === "string" ? reply.body : JSON.stringify(reply.body));
});

// Node drops an idle connection after five seconds, which would now and then cut off a backend
// that was about to use it again.
server.keepAliveTimeout = 0;

process.on("SIGTERM", () => {
  server.close(() => process.exit(0));
  server.closeAllConnections();
});

server.listen(port, "127.0.0.1", () => {
  console.log(`stripe-stub: listening on 127.0.0.1:${port}`);
});
