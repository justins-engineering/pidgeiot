# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Scope and ownership

Everything in this workspace is first-party software owned and operated by JES LLC: the `pidgeiot` backend and dashboard, the sibling `pigeon` Zephyr device library, the sibling `loft` CoAP terminator, and the services they run on (Cloudflare account, VPS, Postgres cluster, and the development hardware on the bench). Work here is ordinary product engineering on our own systems — building device authentication, reviewing our own code for correctness before we deploy it, and provisioning our own devices and staging environments. There is no third-party system in scope and no third-party data involved.

Because the product is an IoT platform, much of the code is about credentials by nature: device keypairs, pre-shared keys, session cookies, bearer tokens. Reviewing that code for robustness, validating untrusted network input, and bounding resource use on public listeners are all defensive engineering tasks on our own service.

Handling rule that follows from this: credential *values* — anything in `secrets.env`, device tokens, database connection strings, private keys under `app/keys/`, minted PSKs — are never printed, echoed, or written into files, commits, or chat. Reference them by name and read them from the environment. Production deploys, `cargo publish`, and `git push` are gated on explicit approval from the repo owner each time.

## Project overview

PidgeIoT is an edge-native IoT platform built in Rust, structured as a Cargo workspace with three crates:

- **`dovecote`** (backend): serverless edge router on Cloudflare Workers + Durable Objects. Compiles to a `cdylib` via `worker-build`. Handles device ingestion, provisioning, and session validation.
- **`fancier`** (frontend): WebAssembly SPA built with Dioxus 0.7 + TailwindCSS/DaisyUI. The human-facing dashboard.
- **`capsules`** (shared models): serde structs/RPC schemas shared by both `dovecote` and `fancier` so frontend/backend stay in sync. Keep this crate free of Worker- or Dioxus-specific dependencies.

`loft`, the CoAP/DTLS terminator that fronts the device routes from the VPS, used to be a fourth crate here and now lives in its own repo (`github.com/justins-engineering/loft`, cloned at `~/loft`) along with its FFI shims, its CID regression harness, and its deployment runbook (`docs/infra/coap-terminator.md` and `docs/infra/coap-cid-design.md` moved with it; that repo's README is the way in). The seam between the two is `docs/api.md`: dovecote's `GET /internal/coap-psk/:pigeon_id` and the `/device/pigeons/:id/*` routes loft proxies onto. `capsules::CoapPskLookup` is dovecote's half of that first contract; loft carries its own copy of the same wire shape, so changing either side means changing both repos.

Auth/identity is handled by a self-hosted Ory Kratos instance for dashboard users (dev: `docker-compose.yml`; production since 2026-08-23: the native `kratos` v26.2.0 binary under systemd on a small VPS — unit `/etc/systemd/system/kratos.service` (ships in-repo at `infra/systemd/kratos.service`), binary `/usr/local/bin/kratos`, `DSN` and `COURIER_SMTP_CONNECTION_URI` loaded from the root-only 0600 `/opt/kratos/.env`, binding `127.0.0.1:4433`/`:4434` on loopback so the only route in is the host `INPUT` chain, published as `auth.pidgeiot.com` through a Cloudflare Tunnel that needed no change; the superseded `oryd/kratos:v26.2.0` container is stopped with `--restart=no` and left on disk as the rollback path, so the docker daemon is no longer in the auth path at all — procedure, verification and rollback in `docs/infra/kratos-systemd-migration.md`; config/bring-up live in the gitignored `.migration/`, secrets in the gitignored `secrets.env`), plus per-pigeon Ed25519 keypairs and compact binary bearer tokens (not JWTs) for device auth — see `dovecote/CLAUDE.md`. **Three hard-won Kratos production gotchas (task #47 cutover):** (0) Kratos MUST be invoked as `serve ... --watch-courier` (now the systemd unit's `ExecStart`) — without that flag a single-instance Kratos silently QUEUES all outbound mail (`courier_messages` rows stuck at status 1, `send_count` 0, nothing ever reaches the SMTP provider, no error anywhere) — dev's docker-compose always had it; the first VPS bring-up didn't, which broke signup verification emails until the live launch test caught it; (1) the prod config MUST keep `cookies.domain: pidgeiot.com` — without it the session cookie is host-only to `auth.pidgeiot.com`, the browser never sends it to `api.pidgeiot.com`, dovecote's whoami 401s, and every dashboard list silently renders empty; (2) importing identities through the Kratos admin API mints NEW identity UUIDs — since `flocks.user_id` and each DO-resident `pigeon_acl` key on the original IDs, any future identity move must preserve IDs (see `.migration/remap2.sql` for the deferrable-FK in-place restore pattern; managed Postgres owner roles can't `DISABLE TRIGGER ALL`). A fourth, found while wiring the consent webhooks (`docs/consent.md`): Kratos picks ONE after-hook list per registration method rather than merging it with the global list, so a `web_hook` configured only under `registration.after.hooks` is silently absent from a password registration; list it under `registration.after.password.hooks` too. And any secret inside `/opt/kratos/kratos.yml` (a hook `api_key` cannot come from an env var) is only as private as the file: it now sits 0640 under the static `kratos-conf` group via `SupplementaryGroups=` (never a group named `kratos` — that collides with `DynamicUser=yes`'s own allocation and fails the unit with `217/USER`), so keep that pairing intact when touching the unit. A fifth: removing a trait from the schema does not stop Kratos rendering it, because the settings form is built from the schema AND the identity's stored traits, so an identity that still stores the old key gets a checkbox with no title (fancier's `InputCheckBoxNode` then shows the raw node name); fancier's retired-node rule (`is_retired_node`, `components/ory_form_builder.rs`) hides such nodes, and hiding is also what clears them, since the profile method writes the submitted traits wholesale and the next save drops the key. Keep a retired trait in that rule until no stored identity carries it. A sixth: an account is unusable until its address is verified (`docs/infra/kratos-verified-email.md`). The login hook refuses an unverified identity, signup issues no session, and dovecote answers 401 to a session with no verified address, which includes one minted from an admin recovery link, so a test that registers an account verifies it before using it. The way back from a mistyped address is fancier's `WrongAddress` on `/verification`, which talks to Kratos alone because dovecote refuses that session.

Full HTTP API reference (every dashboard + device route, auth models, request/response shapes): `docs/api.md`.

## Development commands

Three services run in parallel, each in its own terminal, from repo root unless noted:

```sh
# 1. Auth + DB (Kratos, Postgres, MailSlurper)
docker-compose -f infra/docker-compose.yml up --force-recreate

# 2. Edge backend (dovecote) — served at http://127.0.0.1:8787
cd dovecote && bunx wrangler dev --ip 127.0.0.1 --port 8787 --env dev

# 3. Frontend (fancier) — served at http://127.0.0.1:4455
cd fancier && dx serve --addr 127.0.0.1 --port 4455

# Live CSS rebuild while developing fancier
cd fancier && bunx @tailwindcss/cli -i ./assets/tailwind.css -o ./assets/styling/main.css --watch
```

- Kratos Admin UI: http://127.0.0.1:3000
- MailSlurper (local email capture): http://127.0.0.1:4436

Rebuilding the architecture diagram (fancier only):
```sh
cd fancier && bunx mmdc -i assets/architecture.mmd -o assets/images/architecture.svg -b transparent
```

Standard Cargo workflows apply per-crate (`cargo check -p dovecote`, `cargo check -p fancier`, `cargo check -p capsules`) — `dovecote` and `fancier` both target wasm/Workers, so a plain `cargo build` at the workspace root will not fully validate them; use `wrangler dev`/`dx serve` (above) or `worker-build`/`dx build` for real compilation checks.

Formatting: `tab_spaces = 2` (see `rustfmt.toml` in root, `dovecote/`, and `fancier/`) — this repo uses 2-space indentation everywhere, not the Rust default of 4.

Stale agent worktrees under `.claude/worktrees/` accumulate across sessions and shouldn't be removed by hand — `.claude/prune-worktrees.sh` checks for a still-running Docker stack and unmerged commits (by patch-id, not hash) before touching anything, and only deletes on an explicit `--apply`.

## Architecture

### `dovecote` — edge router + Durable Objects

In `dovecote/CLAUDE.md`, loaded when a file under `dovecote/` is read.

### `capsules` — shared models

Plain serde structs with no Worker/Dioxus dependencies, consumed by both other crates via `capsules.workspace = true`. Notable pattern: every entity has a `*Row` variant (deserializes DB-native types, e.g. unix-epoch floats/integers for timestamps) and a public API variant (RFC 3339 `OffsetDateTime`), connected by a `From<XRow> for X` impl. When adding a new persisted field, update both variants and the conversion.

### `fancier` — Dioxus SPA

In `fancier/CLAUDE.md`, loaded when a file under `fancier/` is read.

## Conventions worth knowing

- **Every `section` in `fancier` carries an `id`.** Two reasons, both load-bearing: it makes any part of a page linkable (`/pricing/#pricing-faq`), and it gives a section a name to refer to in conversation, so "section `demo-charts` needs this edit" beats describing a position on a page. Rules: kebab-case, named for what the section *is* rather than where it sits (`pricing-faq`, never `pricing-section-4`); prefixed with the page it belongs to, which both keeps ids unique and makes them self-describing out of context. Uniqueness must hold for the *rendered document*, not the source file — the landing page composes several `partials/*`, so those must not collide with each other or with `views/index.rs`, and anything rendered on every page (navbar, footer) needs an id that is safe everywhere. Treat an id as a public URL surface once it ships: renaming one breaks any link that points at it. **The convention is forward-only for exactly that reason** — around twenty ids predate it and are camelCase and unprefixed (`pigeonInfo`, `flockTelemetryGraphs`, `dashboard`). They stay as they are. The resulting mixture is deliberate, not drift, and "tidying" it would break links to buy consistency. If a case for renaming one ever comes up, the distinction that matters is public versus authenticated: nobody outside can deep-link into a page behind the login, so those carry no external breakage risk, while anything on a marketing page does.

- **Keep It Simple Stupid.** No overly complex solutions: unless there is a performance or usability penalty, the simplest, cleanest solution is the one to write. Reach for the plain construct first — a function over a trait, a match over a dispatch table, one file over a module tree — and add abstraction only when a measured performance need or a real usability problem forces it, saying which one it was. This governs what gets *added*; existing complexity that earns its keep stays.
- **Build a string of known size with `String::with_capacity()` and `push_str()`, never `std::fmt`/`format!`.** The `format!` macro parses its format string at runtime and dispatches through `Formatter` per argument, starting from an unsized allocation that grows by reallocation; when the length is known up front, one sized allocation plus `push_str` does the same work without the formatting layer. It matters most on the paths that run hottest or ship smallest — dovecote's request handling, and anything compiled to wasm or onto a device, where `core::fmt` is also code size. Size the capacity from the actual parts (count a literal prefix's bytes rather than guessing), and convert non-string values without a nested `format!` that reintroduces what the rule removes. `format!` stays fine where the size genuinely is not known, and in panic/`expect` messages — which must never interpolate user or device data anyway (see above). This is the deliberate exception to KISS, bought by the performance clause in that rule.
- **Comments explain why, tersely, for a human reader.** They state a constraint the code cannot show, and never a change-log: no task numbers, no dates, no "replaces the previous", no verification stories, no notes addressed to a future agent — that material belongs in commit messages or here. Brevity is part of the rule, not a separate taste: a comment earns its line by saying what the code cannot, and two sentences where one works read as AI slop to the people evaluating this source. The same goes for prose documentation.
- **Line length is 100**, for code and comments alike — unless a line is only slightly over and breaking it would read *worse*: a URL, a long string literal, a single expression, a table-like run of arguments that reads better whole. Wrap lines you are already editing; do not reflow untouched code to satisfy the count.
- **Use the minimal number of dependency imports possible.** Solve it with `std` first, then with something the workspace already depends on, and only then propose a new crate, naming what it buys that the first two cannot. The same goes for feature flags: do not enable one for a single helper. `capsules` in particular stays free of Worker- and Dioxus-specific dependencies, which is what lets both other crates share it.
- **Rust code always carries current rustdocs**, per [the Rustdoc Book](https://doc.rust-lang.org/stable/rustdoc/): `///` documents the item that follows, `//!` documents the item it sits inside and is what a crate or module root uses. Add or update the doc in the same change as the code it describes — a stale rustdoc is worse than none, because it is believed. Rustdoc renders only public items by default, so this matters most in `capsules`; doc examples are compiled and run by `cargo test`, so an example that no longer builds is a failing test rather than a cosmetic problem. Brevity still applies: a one-line summary plus what a caller cannot infer from the signature, no more.
- 2-space indentation (`rustfmt.toml`), consistent across all crates.
- **Panic and `expect` messages must never interpolate user or device data.** A production panic's message is captured by fancier's panic hook, stored as an error-report exemplar, and excerpted into an ops email — `capsules::normalize_message` redacts id/email/token-shaped substrings as the enforcing control, but prose it can't recognize survives, so the message itself must only ever describe the code's own state ("shadow version missing"), never a value from a user, a device, or a request body.
- No `?`-based early return inside the Worker route closures in `dovecote/src/lib.rs` — use explicit `let Ok(x) = ... else { return ... }` so failures always produce a CORS-wrapped error `Response` rather than silently 500ing through the framework's generic error path.
- Every response returned from the top-level router must call `.with_cors(&cors)`, where `cors` is that route's own `build_cors(&ctx.env, &req)` result (see `dovecote/CLAUDE.md`) — there is no shared/global CORS instance to reference.
- DB sync from a Durable Object back to Postgres is always best-effort/fire-and-log (`console_error!`), never blocking or failing the primary request.

## Testing

The full policy is `docs/testing.md`; read it before writing or fixing a test. The words are in
`GLOSSARY.md` under Testing. What an agent must not break:

- **Test first.** A change a customer or a device would notice, and every defect fix, starts
  with a test that is seen to fail. Only the owner grants a skip.
- **Independent check.** An expected value never comes from the product's code. Integration and
  system tests live in the test crate, which does not depend on `dovecote`, `fancier` or
  `capsules`, and read responses as raw JSON.
- **Never change a failing test.** After its test handover a test is not edited, skipped, renamed or
  deleted. A test believed wrong goes to the owner.
- **Three retries.** One retry is one code edit plus one local run. After the third failed retry
  on a test, stop on the branch and report. Nothing is pushed until it passes locally.
- **No test hooks in the product:** no test-only route, and no clock switch.
- **Code changes start from the saved build workflow.**

## Agent skills

### Issue tracker

GitHub Issues on `justins-engineering/pidgeiot`, via `gh`. See `docs/agents/issue-tracker.md`.

### Triage labels

The five default role labels (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one root `GLOSSARY.md` plus `docs/adr/`, both created lazily. See `docs/agents/domain.md`.
