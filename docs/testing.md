# Testing policy

The rules every test of `dovecote`, `fancier` and `capsules` follows, and every change to them.
This file is the only copy. The words in bold are defined in `GLOSSARY.md` under Testing.

## The three levels

- **Unit test:** calls one product function directly. It reaches no database, network or outside
  service. Unit tests live inside each product crate, in the file they test, in one
  `#[cfg(test)] mod tests`, as
  [the Rust Book](https://doc.rust-lang.org/book/ch11-03-test-organization.html) lays them out.
- **Integration test:** goes through one entry point of the running product: one route, or one
  dashboard page against the backend. Fast.
- **System test:** follows a whole customer path across the whole product, from sign-up. Slow. Run
  before a deploy. An "end-to-end test" is a system test.

Tests outside the product crates live under `tests/` at the repository root:

| Folder | Holds |
|---|---|
| `tests/api/` | The Rust test crate: integration tests at the API, written with rstest |
| `tests/pages/` | Playwright: one integration test per dashboard page |
| `tests/system/` | Playwright: system tests |
| `tests/support/` | Test helpers for set-up and tear-down |

The test crate does not depend on `dovecote`, `fancier` or `capsules`, so a test there that uses
a product type does not compile. No saved product data is kept in the repository.

## Browser tests

- Playwright runs on Node: `bunx playwright test`. Bun installs the packages.
- A test is named for what the customer does, with one step per action, and finds elements by
  role and visible text.
- The dashboard under test is a build made the way production's is, served locally through
  wrangler. `dx serve` is for developing a page and is not what tests judge.
- Every browser test refuses any request to a host that is not local, and fails if one is
  attempted.
- No automatic rerun, and no comparison of pictures.
- Every page test checks four layout rules on a laptop and a phone screen: the page does not
  scroll sideways; every button and pill sits inside its card; no control's text is cut off; no
  button's label wraps onto a second line. A layout fault that no rule caught is a defect, and a
  fault of a general kind becomes a new rule.

## The independent check rule

1. The expected value never comes from the product's code. It is written out in the test, or
   worked out by the test's own code or an outside tool (openssl, jq, psql) from what the test
   sent. No imported constant, and a round trip alone is not a test. The fault is called a
   **circular check**.
2. Integration and system tests reach the product only through an entry point a customer or a
   device uses (a route, a page, a mail), or by their own SQL against the store. A response is
   read as raw JSON. Reading a write back through a public route is allowed.
3. Test helpers for set-up and tear-down live with the tests, are written apart from the product
   and are never copied from it.
4. A system test sets up through the customer's own routes. An integration test generally uses
   shared data the helpers made once for the run, and a test that needs otherwise says why.
5. Everyday tests use mocks and stubs and reach no outside service. A named few **live checks**
   hit a real service's test mode, on request or on a slow schedule. A stub is written by hand
   and proven by a live check; one with no proof behind it is marked unproven.
6. Unit tests written from now on follow line 1.
7. A schema derived from `capsules` may generate requests for a fuzzer but never judges a
   response.
8. The product carries no test-only route or hook that a test checks through. Waiting on the
   app's ready flag is not a check and is fine.
9. The running product carries no switch that shifts its clock. A unit test passes the time in as
   an argument. An integration test ages its data with its own SQL. Billing time uses Stripe's
   test clocks in a live check.

| | Allowed | Forbidden |
|---|---|---|
| Integration test at the API | Sends a shadow with brightness 40 as the owner, reads the device's shadow route with the run's token, finds 40 in the raw JSON. | Parses the reply with a `capsules` type, or makes the token with dovecote's signer. |
| Integration test in a browser | On the shared account, opens the billing page and finds the text "Builder" in the plan pill, inside its card. | Takes the expected label from fancier's own label function, or builds the address with fancier's route printer. |

## Test first

1. In a build workflow one agent writes the test from the request and the public surface alone,
   without the planned change. Another writes the code and may not edit that test. A small change
   made in one session may have one author, if the test is written and seen to fail before the
   code is touched.
2. The test writer's report quotes the failing output. The failing line is the test's own
   assertion, or the missing route or function when the thing does not exist yet. A connection
   error or a set-up failure does not count.
3. Before a merge a checker runs the new test against the code without the change and sees it
   fail, then with the change and sees it pass. The test and its code land in one commit.
4. A test comes first when a change alters what a customer or a device sees, sends or has stored:
   a new route or page, a changed response, a change to what is stored or billed, a change to how
   a page behaves, and every defect fix. For a defect the first step is a test that shows the
   fault.
5. A refactor, a dependency update, formatting, comments and docs need no new test, but the whole
   suite passes before and after. Wording on a public page needs no test.
6. Only the owner grants a skip, one change at a time. When something is down the fix may go
   first on his word, and the test that shows the fault is written before the task is closed.
7. A new test becomes fixed at its **test handover**, when its writer passes it on with the
   failing output and a sentence or two on what it demands. Before that the writer may change it
   freely.

## Retries

1. A **retry** is one edit to the product's code made to fix a failing test, plus one run of that
   test on the local machine.
2. Nothing is pushed until the failing test passes locally. A CI failure on something that passed
   locally comes back to the local machine and starts its own count.
3. Three retries per failing test. The count follows the test across agents and workflows.
4. Nobody changes a failing test: no edit to the assertion or the expected value, no skip, delete
   or rename, no widened tolerance or timeout, no change to the data it sends. A test believed
   wrong goes to the owner with the reason, uses no retry, and changes only on his word.
5. After the third failed retry the work stops on its own branch as it stood. Nothing is merged,
   pushed or deployed and no edit is undone. The report holds the test's name and failing output,
   the three edits and why each was tried, the suspected cause and one recommended next step.
6. A **rerun** is not a retry. One rerun with no edit is allowed. A test that fails again is a
   real failure and the count starts. A test that then passes is an **unsteady test** and is named
   in the report. The test runner has no automatic rerun.
7. A fault found in code whose tests pass gets its own failing test first, then its own count. It
   is not fixed in passing. Three such faults in one code change stop the work. A backfill step
   records each fault it finds and carries on to the end.

## Outside services

What already runs locally stays real in every test run: Postgres, Kratos, MailSlurper and
GreptimeDB in containers, and Workers, Durable Objects, Queues, R2 and the backend's mail in
wrangler's local runtime.

| Service | In a test run | Live check |
|---|---|---|
| Stripe | A stub server in `tests/support`; the test sends and signs the webhook itself | Through the API and test clocks, in a sandbox kept for tests |
| EU VAT service | A stub with three answers: valid, invalid, member state unavailable | Only the service's own test endpoint |
| Cloudflare management API and dispatch namespace | A stub, written when the backfill reaches the rules; no test touches rules before that | One script on a staging namespace |
| Verizon ThingSpace | Nothing. No test creates a NIDD pigeon | None. The client's tests belong to its own crate |

- The EU VAT stub and the setting for the lookup's address do not exist yet. Until they do, no
  test, generator or scheduled run sends or stores a well-formed EU VAT number.
- A stub's replies are written by hand from the service's public documentation. A live check
  proves a reply by comparing its fields and types with the real one. A real reply is never
  saved in this repository.
- Before any test runs, the test command reads the `test` environment's settings and refuses to
  start if an outside address is not a local one.
- Live checks sit in `tests/live` and have their own command. The ordinary test command and CI
  never run them. They run on the owner's word, and no more than once a week.
- One table in the repository names each stub reply, whether a live check has proven it, and on
  which date.

## Fuzzing

Fuzzing is the machine check at the API. It is done with rules: a rule is a generator of inputs
for a route plus a statement of what must hold for every input. The rules live in `tests/api`
and use proptest.

Every route:

1. No crash: no input makes the backend answer with a 5xx.
2. No reach across: a device's token works only for its own pigeon, a signed-in user acts only
   inside their own organization, and a caller with no session or token is refused.
3. A refusal changes nothing: after a refused request, what is stored is what was stored before.

Device routes, billing routes and routes open to the internet, as well:

4. What was accepted is what is kept: it reads back exactly as the test sent it.
5. What is counted is what was sent: the messages billed and the usage shown equal what the test
   sent, worked out by the test's own arithmetic.

- An input that breaks a rule is cut down to the smallest one that still fails and written out as
  a plain, named integration test. That is a **regression test**. Seed files are not kept.
- The short run goes with the integration tests on every change: the same 64 inputs per rule,
  from a fixed seed, so it cannot fail for a reason unrelated to the change.
- The long run is weekly and local: 10,000 new inputs per rule, one hour at most.
- The local stack for tests runs under its own `test` environment in `dovecote/wrangler.toml`,
  with the rate limits set high. One test per limiter proves it still refuses.
- Requests are sent one at a time. Two requests racing each other are not covered.

## Mutation testing

A mutation run makes one small change to the product's code at a time and runs the unit tests. A
change no test notices has survived. Mutation testing is for the unit tests: it finds the ones
that agree with the code or check nothing. Fuzzing is what tests the API.

1. A mutant is judged by the unit tests only, in `dovecote`, `capsules` and `fancier`.
2. A survivor in code a unit test runs means that test is too weak or circular. The test is
   rewritten with its expected value written out, or the survivor is set aside with a one-line
   reason. The set-asides go to the owner, who can overturn any.
3. A survivor in code no unit test runs is listed and needs no action. That code is the
   integration tests' job.
4. Only the code in question is mutated: a group's code at the backfill, and the changed lines
   for an ordinary change.
5. For an ordinary change it runs once, locally, in the checker's step before a merge. It does
   not run in CI or on a schedule.
6. No percentage is a goal.
7. The run's copy of the tree lives outside the repository and holds no ignored file.

## Commands and gates

| Command | Runs | Brings up |
|---|---|---|
| `scripts/test unit` | The unit tests of `dovecote`, `fancier` and `capsules` | Nothing |
| `scripts/test integration` | `tests/api` with the short fuzz run, then `tests/pages` | The test stack |
| `scripts/test system` | `tests/system` | The test stack |
| `scripts/test` | All three, in that order, stopping at the first level that fails | The test stack |
| `scripts/lint` | `cargo fmt --check`, then `cargo clippy` with warnings as errors | Nothing |
| `scripts/deploy-check` | The check after a deploy, against staging or production | Nothing |

- The test stack is the four containers, the stub server, the backend under the `test`
  environment and a production-style dashboard build. `scripts/test` starts what is not running
  and stops only what it started. One test or one file can be named after the level, and for
  integration one half: `tests/api` or `tests/pages`.
- `scripts/test` needs docker, psql, jq, curl, openssl, ss, setsid, bun, python3 and Node 22.19
  or later. It names a missing one before anything starts.
- A hook runs `scripts/lint` on each commit and `cargo audit` on each push. The hooks are in
  `.githooks`; `git config core.hooksPath .githooks` turns them on in a checkout.
- Mutation, the long fuzz run and live checks each have their own command.

What must pass, and where:

| Gate | Where | Runs |
|---|---|---|
| Before a merge to `main` | Locally | `scripts/lint`, `scripts/test unit`, `scripts/test integration`, then mutation on the changed lines |
| Every pull request and push to `main` | CI | `scripts/lint`, `cargo audit`, `scripts/test unit`, `scripts/test integration` |
| Before a staging deploy | Locally | `scripts/lint`, `scripts/test unit`, `scripts/test integration`; a side branch is allowed |
| Before a production deploy | Locally | See below |
| After any deploy | Locally | `scripts/deploy-check` |

Production takes a commit only when all of these hold:

1. It is on `main`, level with origin, and its CI run is green.
2. `scripts/test system` passed locally at that commit.
3. That same commit was deployed to staging and passed `scripts/deploy-check` there.
4. The commit now running in production is an ancestor of the one going out. Each deploy records
   its commit so that this can be read.
5. The owner says so.

`scripts/deploy-check`:

- Takes a list before the deploy and again after: every route and page that answers, and the
  controls a signed-in page shows. Anything that vanished and is not named in the change fails.
- Loads every page for a standing test account and applies the four layout rules.
- On staging a test pigeon reports, reads its shadow and receives a shadow change.
- On production it writes only as the one pigeon kept for this, and only reads the field
  devices. It exercises no sign-up, payment or mail.
- Reads its credentials from the environment and prints none. It does not run in CI.

Scheduled, and nothing else is:

| What | Where | How often |
|---|---|---|
| The long fuzz run | Locally | Weekly |
| `cargo audit` on `main` | CI | Weekly |
| The reading half of `scripts/deploy-check` against production, which writes nothing | Locally | Daily |

Ceilings. A gate that runs over still passes or fails on its tests; the report names the gate,
its time and its three slowest tests.

| Gate | Ceiling |
|---|---|
| The commit hook on warm code | 30 seconds |
| `scripts/test unit` | 2 minutes |
| `scripts/test integration` | 10 minutes |
| `scripts/test system` | 20 minutes |
| `scripts/deploy-check` | 5 minutes |
| The whole CI run | 20 minutes |

Tests run side by side where they can. A test that cannot share the run's data says so and runs
alone.

## What enforces it

- The test crate's dependency list keeps product code out of integration and system tests.
- Every code change starts from one saved build workflow with these steps fixed in it: read the
  retry record; the test writer writes the test and hands it over; the workflow records a
  checksum of each handed-over test file; the coder makes the test pass in three retries at
  most; the checker sees the test fail without the change and pass with it, compares the
  checksums and runs the whole suite; a short report follows. Work in which a handed-over test
  changed is refused, even when every test passes.
- The retry record is kept outside this repository and is written by the workflow, not by the
  agent making the fix.

The build workflow does not exist yet. Until it does, a session follows these steps by hand.
Nor do `scripts/deploy-check`, the commands for mutation, the long fuzz run and the live checks,
or the scheduled runs.

## The backfill

Tests for what already exists are written in this order. Each new test is written fresh, by the
rules above.

| | What | Level |
|---|---|---|
| 1 | The path a paying customer walks: sign up, pay, create a pigeon, the device reports and reads its shadow, the dashboard shows it, a shadow change reaches the device | system |
| 2 | Device routes: token refresh and everything under `/device/` | integration, API |
| 3 | Billing routes, the Stripe webhook and business details | integration, API |
| 4 | Firmware routes and the step that assigns an image to a pigeon | integration, API |
| 5 | Internal routes, except the Verizon callback | integration, API |
| 6 | Signed-in pages and the sign-in, invite and error pages | integration, browser |
| 7 | Pigeons and flocks | integration, API |
| 8 | Organizations, terms, members and invites | integration, API |
| 9 | Alerts | integration, API |
| 10 | Rules | integration, API |
| 11 | Dashboards and saved dashboard state | integration, API |
| 12 | Public forms, the demo routes, the well-known files | integration, API |
| 13 | Public pages, each only checked to load | integration, browser |
| 14 | NIDD: the Verizon callback and what only a NIDD pigeon does. Waits until NIDD is taken up again | integration, API |

- From step 3 on, each group's routes are fuzzed once its integration tests are written, first
  the routes that take input from a device or the open internet, and a mutation run judges the
  unit tests of the group's code.
- Old tests that call a product function against a real database fit neither level. They are
  replaced as their group is reached. An old test is removed only in the change that adds its
  replacement.
- A circular unit test found on the way is rewritten with its expected value written out, or
  removed if an integration test now covers it.
- `scripts/nidd-synthetic.sh` keeps running as the only NIDD check until step 14 is done.

## Not decided yet

- How a test reaches an entry point that is not a route: the queue consumer, the scheduled job,
  WebSocket messages.
- Two requests racing each other.
