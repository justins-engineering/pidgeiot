# What stands behind each stub reply

`stripe-stub.mjs` answers in place of Stripe. Each reply was written by hand from the page named
here, all under `https://docs.stripe.com/api/`, as the pages stood at version `2026-12-16.endive`.
A reply is **proven** when a live check has compared its fields and types with a real one. Until
then it says only what the documentation says. The date is that of the proof.

| Reply | Page | State | Date |
|---|---|---|---|
| `POST /v1/customers` | `customers/create` | unproven | |
| `GET /v1/customers/{id}` | `customers/retrieve`, `customers/object` | unproven | |
| `POST /v1/customers/{id}` | `customers/update` | unproven | |
| `POST /v1/tax_ids` | `tax_ids/create`, `tax_ids/object` | unproven | |
| `DELETE /v1/tax_ids/{id}` | `tax_ids/delete` | unproven | |
| `GET /v1/prices` | `prices/list`, `prices/object` | unproven | |
| `GET /v1/checkout/sessions` | `checkout/sessions/list` | unproven | |
| `POST /v1/checkout/sessions` | `checkout/sessions/create` | unproven | |
| `POST /v1/checkout/sessions/{id}/expire` | `checkout/sessions/expire` | unproven | |
| `GET /v1/subscriptions` | `subscriptions/list` | unproven | |
| `GET /v1/subscriptions/{id}` | `subscriptions/retrieve`, `subscriptions/object` | unproven | |
| `POST /v1/subscriptions/{id}` | `subscriptions/update` | unproven | |
| `POST /v1/billing_portal/sessions` | `customer_portal/sessions/create` | unproven | |
| `GET /v1/billing/meters/{id}` | `billing/meter/retrieve` | unproven | |
| `POST /v1/billing/meter_events` | `billing/meter-event/create` | unproven | |
| The errors: 400, 401, 404 | `errors`, and `/error-codes` | unproven | |

## Where the pages leave a choice

- `tax_ids` is in a customer only when the request has `expand[]=tax_ids`.
- `recurring.meter` is among a price's attributes but not in the page's example. A price whose
  lookup key contains `overage` is metered and has one; any other is licensed and has `null`.
- A subscription's period is on each item. The pages show none on the subscription itself.
- The pages do not say what a list answers for a customer that does not exist. The stub sends an
  empty list. They give no example of an error either: the status and the wording are the stub's
  reading of the tables. A test that depends on one queues the reply it means.
- The example of a meter event has `livemode: true`; the stub sends `false`, as everywhere else.

## What the stub does not do

- It ignores `Idempotency-Key`: Stripe answers a repeated key with the first reply, the stub does
  the work again.
- Prices are made up: each is 10 dollars a month, and a checkout session states no total.
- Any lookup key gets a price, a misspelled one too; Stripe returns only prices that exist. A
  billing test checks the keys the backend sent, through `GET /_stub/requests`.
- It cannot keep a queued reply for `GET /v1/prices` or `GET /v1/billing/meters/{id}` to one test:
  these requests hold no organization or customer id, so another test's request can take the reply.
  A test that queues one runs alone.
- It checks few parameters and ignores one it does not know in a `POST` body. The recorded request
  shows what was sent. An unknown query parameter gets a 501.
- Nobody can pay on its checkout page. A test stores the subscription with
  `PUT /_stub/subscriptions/{id}` and sends the webhook itself.
