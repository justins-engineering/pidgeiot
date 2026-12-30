# Consent: the trait, the record, and how they are wired

Two things have to describe the same event: the words a person reads when they agree to
something, and the record that shows they agreed. GDPR Article 7(1) puts the burden of
demonstrating marketing consent on us, and contract formation asks the same question of a
Terms of Service: a tick with nothing behind it is not something we can rely on.

Most of this file is marketing consent, which came first and is the more configured of the
two. **Terms assent has its own section at the end**; it shares the table and nothing else,
and it involves no Kratos configuration at all.

This was built before there were users to backfill, which is the only time it is cheap.

The wording itself, and the reasoning behind each string, is owner-facing and kept outside
this repo. This file is the engineering half:
what exists, why it is shaped this way, and what the owner has to apply by hand.

## The split

| | Where | Who writes it | What it is |
|---|---|---|---|
| **State** | `traits.marketing_emails` on the Kratos identity | the person, via the registration and settings forms | what they want now |
| **Evidence** | `consent_events` in Postgres | dovecote only, via `POST /internal/consent` | what they chose, when, against which notice |

The reason for the split is that the settings form hands the subject full control of their own
traits. An `at`/`source`/`notice_version` trait would be evidence the person it is evidence
against can rewrite, which is not evidence — and Kratos renders every property of an object
trait as its own form input (the existing `name` object is why settings shows First Name and
Last Name separately), so those three would have arrived as three editable boxes. The trait is
therefore one bare boolean, and everything that makes the event provable is server-side.

Both halves are declared in `capsules/src/consent.rs` — the label, the helper lines, and the
one rule (`consent_transition`) that decides whether a flow writes a row. They are in the
shared crate so the words on the form and the record behind them cannot move independently.
The notice version every row is stamped with is `capsules::PRIVACY_NOTICE_VERSION`, at the
crate root rather than in this module because the privacy page renders the same constant as
its "Last updated" line: at the moment a row is written, the page and the row name the same
notice, except across the minutes of a version deploy — see "Bumping a document's version".

### What a row holds, and what it deliberately does not

`seq`, `identity_id`, `purpose` (`marketing_emails`, named after the trait so the two are
obviously the same thing), `kind` (`granted`/`withdrawn`), `source`
(`registration`/`settings`/`import`, plus `gate`/`checkout` on Terms assent rows only),
`notice_version`, `flow_id`, `org_id` (a checkout assent's organisation, NULL everywhere
else), and `at`.

There are also `ip` and `user_agent` columns, and **they are left empty by every writer**. The
privacy notice discloses addresses and user agents only as transient web logs kept "for
debugging and abuse prevention"; keeping one against an identity as consent or contract
evidence is a different purpose with a different retention, so it needs its own line in the
notice first. The columns exist so that switching them on is a config change rather than a
migration: add two lines to each `.jsonnet` (they are written out in a comment there), and
dovecote already stores and truncates what arrives.

### Only transitions are recorded

A registration with the box left alone writes nothing: there is no consent to evidence, and a
"withdrawn" row for someone who never granted would be a fiction. A settings save that leaves
the trait where it was writes nothing either.

Recording every save instead would bury the two events that matter in a pile of rows saying
nothing changed — and each of those rows would carry the notice version in force at the time,
making it look as though consent had been re-given against a notice the person may never have
been shown.

The rule is one line of Rust (`capsules::consent::consent_transition`, unit-tested) and one
`WHERE` clause in dovecote's single `INSERT ... SELECT`. It is one statement rather than a read
followed by a write because two settings saves in flight would otherwise both see the old state
and both append.

## The route

`POST /internal/consent` — full reference in `docs/api.md`. Service-internal, like the PSK
lookup: the only legitimate caller is our own Kratos.

- **Secret:** `KRATOS_HOOK_SECRET`, a Worker secret, presented in an `X-Kratos-Hook-Secret`
  header. Its own header rather than `Authorization` because Kratos's `api_key` hook auth sends
  a bare value, not a `Bearer` credential. Compared in constant time, checked before the body
  is read.
- **Refuses with 403, never 401.** A 401 from this API is the dashboard's sign-out signal
  (`fancier`'s `dispatch()`), so a misconfigured hook secret must not be able to sign anyone
  out.
- **Fails closed.** An unset or blank secret refuses every call. This route writes evidence for
  a legal claim; a deploy that forgot the secret should record nothing rather than record
  whatever it is told.
- **The notice version and the timestamp are stamped server-side**, never taken from the body.
  Kratos has no idea which notice was on screen, and a caller-supplied version is an assertion
  rather than a record.

### Setting the secret

```sh
# production
cd dovecote && bunx wrangler secret put KRATOS_HOOK_SECRET
# staging
cd dovecote && bunx wrangler secret put KRATOS_HOOK_SECRET --env staging
```

Dev reads it from the gitignored `dovecote/.dev.vars`, where it holds an obviously-dev literal
(`dev-only-consent-hook-secret`) that matches the one in `schemas/kratos/kratos.yml`. Generate
the real ones with something like `openssl rand -base64 32`, and give staging and production
different values. Whatever value an environment's Worker holds, that environment's Kratos
config must hold the same string.

## Kratos configuration

Two hooks, both `response.ignore: true`.

That flag is the significant choice. Ignoring the response means Kratos fires the call
asynchronously and a failure never reaches the person: signup and settings still succeed if
dovecote is down. What it costs is a lost row in exactly that case. It is the right trade
because a consent record must not be able to fail a signup, and because the loss is
recoverable — the trait still carries the person's choice, so the reconciliation below can find
and repair any gap. The opposite setting would mean a backend outage takes registration with
it. Verified live: with dovecote unreachable, Kratos retried three times, logged
`Webhook request failed but the error was ignored`, and the registration completed normally.

### Dev (in-repo, already applied)

`schemas/kratos/kratos.yml` carries both hooks, and `schemas/kratos/hooks/*.jsonnet` the two
bodies. `infra/docker-compose.yml` gained `extra_hosts: host.docker.internal:host-gateway` on
the `kratos` service, because the hook posts to `wrangler dev` running on the host rather than
in the compose network.

One caveat when exercising consent locally: the documented dev command binds
`wrangler dev --ip 127.0.0.1`, which a container cannot reach. Start it on an address the
bridge can see for the duration:

```sh
cd dovecote && bunx wrangler dev --ip 172.17.0.1 --port 8787 --env dev
```

(`172.17.0.1` is the docker0 gateway — reachable from containers, unlike loopback, and unlike
`0.0.0.0` it does not expose the dev API to the rest of the network.) Leaving the default
loopback bind is harmless the rest of the time: the hook fails, the failure is ignored, and
registration works.

**Where the hook goes matters, and the obvious placement silently does nothing.** Kratos picks
*one* hook list per registration method: the method's own if it has one, the global
`registration.after.hooks` otherwise — it does not merge them. A web hook configured only in
the global list was simply absent from a password registration's executor chain, with no error
anywhere. So the config repeats it (a YAML anchor, so there is one copy of the text):
`password` and `passkey` have their own lists and each carries it, and the global entry covers
any other method. It is first in those lists because `show_verification_ui` redirects, and a
hook after a redirecting one is a hook that may not run.

The settings hook hangs off `settings.after.profile.hooks` rather than the flow-wide list:
`profile` is the only method that can move a trait, so a password or TOTP change firing it
would be a round trip that can only ever conclude nothing changed.

### Production — for the owner to apply on the VPS

Production Kratos is the systemd binary described in `docs/infra/kratos-systemd-migration.md`;
its config is not in this repo. Three files change under `/opt/kratos/`.

**1. `identity.user.schema.json`** — add the trait and delete `subscribed`, matching
`schemas/kratos/identity.user.schema.json` in this repo exactly:

```json
"marketing_emails": {
  "type": "boolean",
  "title": "Email me occasional product updates about PidgeIoT"
}
```

Adding an optional property breaks nothing, and removing `subscribed` breaks nothing either —
both verified on the dev stack, see the section on it below.

**2. `/opt/kratos/hooks/`** — copy `schemas/kratos/hooks/consent-registration.jsonnet` and
`consent-settings.jsonnet` from this repo, unchanged.

**3. `kratos.yml`** — add the blocks below. `<SECRET>` is the same string put into the Worker
secret above.

```yaml
selfservice:
  flows:
    registration:
      after:
        # Global list: covers every method that has no list of its own.
        hooks:
          - &consent_registration_hook_entry
            hook: web_hook
            config:
              url: https://api.pidgeiot.com/internal/consent
              method: POST
              body: file:///opt/kratos/hooks/consent-registration.jsonnet
              response:
                ignore: true
              auth:
                type: api_key
                config:
                  name: X-Kratos-Hook-Secret
                  value: <SECRET>
                  in: header
        password:
          # Kratos does not merge the global list with a method's own, so
          # the hook has to be repeated here. Keep the web hook FIRST, and
          # add no `session` hook: see docs/infra/kratos-verified-email.md.
          hooks:
            - *consent_registration_hook_entry
            - hook: show_verification_ui
        passkey:
          hooks:
            - *consent_registration_hook_entry
            - hook: show_verification_ui

    settings:
      after:
        profile:
          hooks:
            - hook: web_hook
              config:
                url: https://api.pidgeiot.com/internal/consent
                method: POST
                body: file:///opt/kratos/hooks/consent-settings.jsonnet
                response:
                  ignore: true
                auth:
                  type: api_key
                  config:
                    name: X-Kratos-Hook-Secret
                    value: <SECRET>
                    in: header
```

Then `sudo systemctl restart kratos` and confirm `http://127.0.0.1:4433/health/ready` answers
200. Staging shares production Kratos, so this one apply covers both dashboards; point the URL
at `https://api.pidgeiot.com` (production dovecote) and accept that a staging registration
records a row through production dovecote, or add a second Kratos config if that matters later.

**File permissions.** `/opt/kratos/kratos.yml` holds `<SECRET>` and is `root:kratos-conf` 0640
on the host; the unit reaches it through `SupplementaryGroups=kratos-conf`. `DynamicUser=yes`
gives the service an ephemeral uid that can otherwise read only world-readable files, so the
0644 the file started at exposed the secret to every local account. Annex II A.5 of the DPA
states that restriction as a fact, so the mode and the unit's supplementary group have to stay
together: either alone leaves the service unable to start or the secret world-readable. The
group must NOT be named `kratos`: `DynamicUser=yes` allocates a dynamic user and group named
after the unit, and a static namesake group collides with that allocation, failing the start
with `217/USER` (observed live). Kratos has no file-based input for a hook secret and Ory's
config loader cannot set a list item from an environment variable, so there is no way to keep
the value out of the config file entirely.

## Removing `subscribed`, and the node that outlives it

`subscribed` is the bare boolean this replaces. **Nothing read it.** A grep across the
workspace found it only in `schemas/kratos/identity.user.schema.json`; every other match in
`dovecote`, `fancier` and `capsules` is the unrelated word inside a Stripe billing comment.
It had no consumer, no purpose attached to it, and no record behind it. It is gone from the
schema in the same edit that adds `marketing_emails`, because declaring both would put two
subscribe-shaped checkboxes on the registration form — the opposite of the clarity Article
7(2) asks for.

The obvious worry is that `additionalProperties: false` makes an identity whose *stored* traits
still carry `subscribed` invalid, and Kratos revalidates traits on every settings save. **It
does not.** Verified on the dev stack rather than reasoned about, which is worth doing because
the actual behaviour has a surprise in it:

- An identity whose stored traits carried `subscribed: true` **signed in normally** and its
  settings flow **rendered** under the new schema.
- Its **settings save succeeded** (303), and the stale key **dropped out of storage** — the
  profile method writes the submitted traits object wholesale, and the form no longer carries
  that field, so saving is what cleans it up.
- **But Kratos still renders a node for it.** The profile form is built from the schema *and*
  the identity's stored traits, so the flow came back with a `traits.subscribed` checkbox
  carrying the stored value and — having no schema entry to take a title from — **no label at
  all**. `InputCheckBoxNode` falls back to the node name, so that person would see a ticked box
  labelled `traits.subscribed`.

So `fancier` hides the node by name (`is_retired_node`), and hiding it is also what clears it:
the form posts every trait except that one, and the next profile save drops the key. The rule
also covers `traits.marketing_consent.granted`, the object trait that was briefly on `main`
before being flattened — no production identity ever saw it, so that line can go sooner.

**To finish the cleanup**, once the counts below are zero everywhere:

```sql
SELECT count(*) FROM identities WHERE traits ? 'subscribed';
SELECT count(*) FROM identities WHERE traits ? 'marketing_consent';
```

Then delete `is_retired_node` and its call site. Nothing else is left to do: the schema entry
is already gone. If a stubborn identity needs the key removed without waiting for its owner to
save, use `PATCH /admin/identities/<id>` with a JSON Patch removing `/traits/subscribed` —
**PATCH, never import**, because importing mints new UUIDs and `flocks.user_id` and every
Durable Object's `pigeon_acl` key on the existing ids.

## Kratos schema versioning: why this is an in-place edit

Kratos identifies schemas by id (`identity.schemas[].id`, `user` here) and stores the id each
identity was created against. The two ways to change one are to edit it in place or to publish
a new id and move identities onto it.

**In place is right for this change**, because adding an optional property is not a breaking
change: every existing identity validates against the new schema unaltered, so there is nothing
to migrate. A new schema id would buy nothing and cost a per-identity write, and every write
against Kratos identities is a chance to trip the id-preservation rule above.

Removing `subscribed` in the same edit looks like the breaking case, and is the reason to
check rather than assume. It is not: an identity carrying the stale key still signs in, still
renders its settings form, and still saves it — the section above has the evidence. So this
stays one in-place edit of the `user` schema.

A new id earns its keep when a change really would make existing identities unusable —
tightening a type under stored values, or adding a `required` entry nothing carries. Neither is
in sight. If one ever is, the answer is `user_v2` plus a per-identity `schema_id` **PATCH**,
never an import.

## Terms assent

The second purpose on the same table, and a different kind of record: not a choice a person
can withdraw, but evidence that an account accepted a published version of the Terms of
Service. The attorney's memo asks for an affirmative act, reasonable notice, and a server-side
record of version, account and time, kept before we rely on the liability cap, the forum
clause, the jury waiver or the DPA the Terms incorporate. The design and its reasoning are in
`docs/design/terms-assent-and-legal-pages.md`.

**No Kratos configuration is involved.** No identity-schema change, no new trait, no jsonnet
hook, no new Worker secret, nothing for the owner to apply on the VPS. There is no trait
because there is nothing for the person to own: the record is the whole thing, and a trait
would be evidence its subject could edit.

### Two writing surfaces

| Surface | `source` | `org_id` | Written by |
|---|---|---|---|
| The assent gate a signed-in browser meets before any dashboard route | `gate` | NULL | `POST /account/terms` |
| The purchase itself | `checkout` | the organization being bound | `POST /orgs/:org_id/billing/checkout` and `PUT /orgs/:org_id/billing/plan` |

The registration checkbox writes nothing. There is no identity to key a row on at the moment
it is ticked, and the row the product relies on is the gate's, written against an
authenticated session with the server's own clock. Registration's job
is notice and a first affirmative act; the gate is the enforcement, which is also what covers
accounts that existed before any of this.

Both money-taking routes refuse without a current-version row and then write their own; a
plan change is a fresh commitment at a new price, so the rule cannot stop at checkout.

Notice followed by continued use, one of the DPA's three acceptance routes, leaves no row at
all: its evidence is the sent message, kept outside this database with the signed legal records,
and `docs/legal/README.md` carries the step that sends it.

A `checkout` row always appends, even when a `gate` row for the same version is already on
file. It is a distinct act: it names an organization and carries the authority-to-bind
representation the Terms extract, and an abandoned checkout leaves no Stripe object to
recover that from.

### The transition rule is not reused

`capsules::consent::consent_transition` and the marketing writer's
`WHERE $3 <> COALESCE(...)` predicate both suppress a second `granted` row for the same
identity and purpose *regardless of version* — which is exactly the shape of assent to a new
version. `record_terms_assent` uses its own predicate instead: append only when no `granted`
row exists for this identity, purpose **and version**. The decision is inside the INSERT for
the same reason the marketing one is: one statement instead of a read and then a write. It
narrows the common case rather than guaranteeing uniqueness — two tabs accepting at the same
moment each read their own snapshot under READ COMMITTED and both append, which the reader
absorbs by taking one row, and which the checkout path does deliberately anyway.

The widened `source` CHECK covers the whole table, so it no longer rejects a marketing row
claiming `gate` or `checkout`. `POST /internal/consent` refuses those two values itself, which
is one line where a purpose-aware CHECK in three schema copies would be the same guarantee at
several times the cost.

### Two schema changes, one of them dangerous

`source` is CHECK-constrained in three places and `CREATE TABLE IF NOT EXISTS` is inert
against a table that already exists, so without an explicit widening the first `gate` insert
fails at runtime on every deployed database while passing every local test against a fresh
one. `infra/migrations/2026-09-14-terms-assent.sql` widens it and adds the nullable `org_id`
column; `ensure_consent_tables` carries the same statements so a database the migration was
not run against heals itself on the next request. The widening is conditional: it discovers
the constraint's real name rather than assuming it, and the loop finds nothing after the first
run, so a warm isolate never takes the table's exclusive lock.

### Retention differs from a marketing row

A marketing row is deleted with the identity. A Terms assent row is not: the published
retention table keeps it afterward, as needed to establish or defend our contractual rights or
comply with legal obligations, which is the Article 17(3)(e) ground. The evidence is worth
least at the moment it would be destroyed, because that is when the counterparty has left. The
DPA agrees: Section 2.2 makes the Privacy Policy the governing document for provider-controlled
records, Section 8.2 excepts retention the policy expressly provides for, and Annex II G.3
names the acceptance record among the retained provider-controlled records rather than among
the items account deletion removes. The row carries no address and no user agent either way.

### Bumping a document's version

Each of the four published documents dates itself from its own constant, and all four are
bumped the same way: fancier first, then dovecote, with the documents under `docs/legal/`
updated in the same commit as the constant. Only one of the four re-gates anyone.

`capsules::TERMS_VERSION` is the Terms page's "Last updated" line and the version every assent
row is stamped with. Bumping it asks every account to accept again on its next sign-in, so a
wording fix that needs no fresh assent must not move it.

`capsules::PRIVACY_NOTICE_VERSION` is the Privacy Policy's own line and the version stamped on
every marketing consent row. Bumping it asks nothing of anyone: consent already given stays in
force, there is no re-consent prompt, and the rows that name the superseded notice resolve
back to their text through `docs/legal/archive/`, which is what that directory is for.

`capsules::DPA_VERSION` and `capsules::SUBPROCESSORS_VERSION` date the DPA and the sub-processor
list. Neither is stamped on any row and neither re-gates anyone, which is why they exist: the
list changes under the DPA's own Section 6 far more often than the Terms change, and dating that
change off `TERMS_VERSION` would ask every account to accept the Terms again.

1. Update the documents under `docs/legal/` and set that document's constant to the deploy
   date. Superseded text is archived in the same commit — as
   `docs/legal/archive/privacy-<version>.md`, `dpa-<version>.md` or
   `subprocessors-<version>.md`, named for the version the page carried — or a row naming it
   stops resolving to anything.
2. Apply the migrations to staging, deploy **fancier first, then dovecote**, and sign in: the
   gate appears, accepting clears it, and a reload inside 30 seconds does not bring it back.
   That window is the check that matters — the read is uncacheable by design, and a reload
   after the Hyperdrive window has expired proves nothing.
3. Apply the migrations to production, then deploy in the same order.

The order is not cosmetic. dovecote first means it answers the new version while the pages
still render the old one, the gate fires, and every row written in that window says an account
accepted text it was never shown. The other order writes no assent rows at all.

No order satisfies every constant at once, and it is worth knowing which way it breaks. In
the fancier-first window `/privacy/` shows the new notice while dovecote still stamps the old
version on any marketing row the registration hook writes. That is the harmless
direction — the row names text that was on the page minutes earlier and is archived — and the
window is a deploy apart, not a staged rollout. The assent rows are the ones a court reads, so
they get the order that protects them.

If the gate walls everyone out after a bump, roll back in the opposite order: **dovecote first,
then fancier**, each to its build from before the bump. The old dovecote calls the old version
current again, and `load_terms_assent` looks for a row naming the current version before it falls
back to the newest, so an account that accepted both versions passes too. Rolling fancier back
alone makes it worse: the versions disagree, and `TermsGate` shows its "being published" panel,
which has no accept button. If no version moved, the previous fancier is enough.

## Reading the current state

**The dashboard reads the trait, and there is no new route for it.** The settings page already
renders the checkbox from the Kratos settings flow, with its current value, through the same
`ory_form_builder` as every other trait — that *is* the read path, and it is the same control
that performs the withdrawal, which is what makes withdrawal as easy as granting (Article
7(3)).

The `consent_events` table is deliberately not exposed to the dashboard. It is the evidence,
its audience is us and a regulator, and putting it on a subject-editable surface invites
exactly the confusion the split above exists to avoid.

Subject access request — everything on file about one person, both purposes. Project
`purpose` or the answer runs marketing consent and Terms assent together:

```sql
SELECT purpose, kind, source, notice_version, at
  FROM consent_events WHERE identity_id = '<id>' ORDER BY seq;
```

Account-deletion erasure — delete the rows rather than anonymise them (a consent event is
*about* the identity and nothing else, so a row with the id removed means nothing), and only
alongside deleting the identity itself. Scope it to the marketing purpose: the assent rows are
retained by the published table and deleting them is the one thing this statement must not do.

```sql
DELETE FROM consent_events
  WHERE identity_id = '<id>' AND purpose = 'marketing_emails';
```

The retained assent rows name an identity that no longer exists, so the DSAR log keeps the
identity-to-email mapping for a deleted account or they evidence nothing.

Both statements are repeated in the migration headers, which is where the erasure runbook
already looks.

## Reconciling a lost row

This section is about marketing consent only. A Terms assent has no trait to reconcile
against: a missing row means the account is asked again on its next sign-in, which is the
whole repair.

Because the hooks ignore failures, a dovecote outage can leave a person whose trait says
`granted: true` with no `granted` row, or no row at all. The trait and the table disagreeing is
detectable, and the trait is the person's actual choice:

```sql
-- against the Kratos database: who currently wants marketing email
SELECT id FROM identities WHERE (traits->>'marketing_emails')::boolean IS TRUE;
```

Compare that set against the identities whose newest `consent_events` row is `granted`.
Anything in the first set and not the second consented without the record landing. Repair it by
posting to `POST /internal/consent` with `source: import` and the identity id — `import` exists
for exactly this, so a reconstructed row stays distinguishable from one a person's own click
produced.

The reverse gap (a row saying granted, a trait saying otherwise) means a withdrawal was lost,
and it matters more: acting on it would mean mailing someone who opted out. Treat the trait as
authoritative in both directions.

## Relationship to the wording document

Every string a person reads — the label, the helper line, the settings withdrawal text and the
list of email that keeps arriving — is verbatim from that owner-facing wording, and the
shape follows its
correction to `phases.md`: one flat boolean trait, `subscribed` replaced rather than kept
alongside, and the evidence in a backend-write-only append-only table.

One thing that document leaves open is settled here rather than by it: it offers the request's
IP and user agent "if we want them". The columns exist and stay empty, because the privacy
notice does not yet cover keeping either as consent evidence. See the section on what a row
holds.
