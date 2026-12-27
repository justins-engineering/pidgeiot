# Activity alerts

What dovecote mails `OPS_ALERT_EMAIL` when something unusual happens to the platform, and the
setup each alert needs. All three are off wherever `OPS_ALERT_EMAIL` is unset, which is
everywhere but production.

| Alert | Source | Mailed |
|---|---|---|
| New accounts | Kratos's after-registration web hook | At most one email per 5 minutes |
| Feedback sent straight to the API | `POST /feedback` | With the feedback email itself |
| Cloudflare Access logins | Access's authentication log | At most one email per 5 minutes |

None of them mails or stores a visitor's IP address. The privacy policy keeps those in web logs
for 7 days, and the alerts stay inside that: a feedback alert names the Cloudflare Ray ID,
which finds the request and where it came from in the Worker's logs. A new-account alert names
the account by its id, not its email address. The Access login alert does name an IP address,
the one that logged in to one of our own Access applications. That is ours
or an intruder's, never a customer's, and Cloudflare keeps it in the Access log either way,
for as long as the plan sets.

## New accounts

Kratos posts every registration to `POST /internal/signup`. dovecote queues it in
`signup_events`, and the 5-minute cron mails the oldest 40 as one email and deletes exactly
those rows (`helpers/signups.rs`). So one signup is one email within 5 minutes.

Every queued account is named in some email. When more than 40 wait, the email says how many are
left and the next runs mail them in the order they registered, so a flood cannot push an
account out unseen. It can delay one: a thousand signups take about two hours to mail.

The email names an account by its Kratos identity id. Look the id up in the admin console
([kratos-admin-ui.md](kratos-admin-ui.md)) to see the address. dovecote never stores or mails
the address the hook sends. It only checks the domain.

An account at one of our own domains or at a placeholder domain (`example.com`, `.test`, and
the other names RFC 2606 reserves) is marked and listed before the others in its email,
because nobody outside can verify an address there. Five or more accounts waiting make the
subject "Signup burst". The rules are `capsules::signups::signup_flag` and
`format_signup_digest`.

An account is mailed when it registers, before it verifies its address. That is the point: a
registration that never verifies is the one worth seeing.

The hook is the only source, and a signup it fails to deliver is lost. Kratos retries twice,
logs "Webhook request failed" and drops it, and the registration still succeeds. So an account
made while dovecote or its database is down, or while the hook secret is wrong, is never
mailed. After such an outage, list the accounts Kratos made in it, with the Kratos connection
string in your shell as `KRATOS_PSQL_CONNECTION`:

```sh
psql "$KRATOS_PSQL_CONNECTION" -c "SELECT created_at, traits->>'email' AS email
  FROM identities WHERE created_at > now() - interval '2 days' ORDER BY created_at"
```

### Setup

1. Apply `infra/migrations/2026-12-25-signup-events.sql` to production and staging. The first
   hook would create the table in production, but the account purge
   ([account-deletion.md](account-deletion.md)) reads it in both.
2. Deploy dovecote.
3. On the VPS, copy `schemas/kratos/hooks/signup.jsonnet` to `/opt/kratos/hooks/`.
4. Edit `/opt/kratos/kratos.yml`, on top of the edits in
   [kratos-verified-email.md](kratos-verified-email.md). Add the hook to the global list,
   `selfservice.flows.registration.after.hooks`, after the consent hook. `<SECRET>` is the value
   the consent hook already carries.

   ```yaml
   - &signup_hook_entry
     hook: web_hook
     config:
       url: https://api.pidgeiot.com/internal/signup
       method: POST
       body: file:///opt/kratos/hooks/signup.jsonnet
       response:
         ignore: true
       auth:
         type: api_key
         config:
           name: X-Kratos-Hook-Secret
           value: <SECRET>
           in: header
   ```

   Then repeat it in both method lists. Kratos picks one list per method and does not merge
   them, so a list without the hook raises no alert for that method. It goes before
   `show_verification_ui`, which redirects.

   ```diff
            password:
              hooks:
                - *consent_registration_hook_entry
   +            - *signup_hook_entry
                - hook: show_verification_ui
            passkey:
              hooks:
                - *consent_registration_hook_entry
   +            - *signup_hook_entry
                - hook: show_verification_ui
   ```

5. `sudo systemctl restart kratos`, then confirm `http://127.0.0.1:4433/health/ready`
   answers 200.

To check it, register a throwaway account. The email arrives after the next cron run.

## Feedback sent straight to the API

The site's form always sends the page path, and a browser can only post JSON to the API from
the site's own origin. A `POST /feedback` with no page path or another `Origin` therefore did
not come from the form, and its email's subject ends "sent straight to the API". A script can
send both values, so an email without those words does not prove the post came from the form.

Every feedback email carries the Ray ID. To find where the post came from, search the dovecote
Worker's logs for it within 7 days. The route logs the caller's IP address beside it and, for a
post sent straight to the API, the country and network on the next line.

Each accepted post is an email, so two limits apply:

- 5 posts a minute from one address (`FEEDBACK_LIMITER`). A caller that changes address gets a
  fresh allowance.
- 30 posts in one clock hour from everyone together (`FEEDBACK_PER_HOUR` in
  `helpers/feedback.rs`), counted in `feedback_hours`. Past it the form asks the sender to try
  again later, the post is not kept, and ops gets one email, "Feedback is paused until the next
  hour". A flood therefore shuts out real feedback too until the next hour. The contact page
  still works.

If the count fails, the post is mailed, so an outage does not also silence feedback. Apply
`infra/migrations/2026-12-27-feedback-hours.sql` to production before the deploy. Staging mails no
feedback and counts none.

## Cloudflare Access logins

Access guards `kratos-admin.pidgeiot.com`, where one login can read every identity and mint a
recovery link for any account. Cloudflare mails a login code when one is requested but says
nothing when a login succeeds. Every cron run reads Access's authentication log and mails each
login it has not mailed before, allowed or blocked (`helpers/access_logins.rs`).
`access_logins_seen` holds the Ray ID and time of each mailed login for a day.

A run reads from 15 minutes before the last read that worked, up to 23 hours back. Until one
has worked, it reads from 15 minutes before the alert's first run. So after a database outage,
a dead token, a wrong account id at setup, or missed cron runs, the logins made in between are
still mailed. The log comes newest first, and a page of 25 or more records may have left older ones
out. The run then asks for what is older than that page, up to 10 pages.

The read is not narrowed to one application, so a login to any Access application on the
account is mailed, staging included. The email names the application. A record with no user
email is a service token or another non-identity event and is dropped, and so is a logout.

A login is recorded as mailed only after its email is sent. A run that stops in between mails
it again on the next run, so a login can arrive twice but is never lost.

The Access log is where to look when the alert misses a login, and
[how long Cloudflare keeps it](https://developers.cloudflare.com/cloudflare-one/insights/logs/#log-retention)
depends on the Zero Trust plan: 24 hours on Free, 30 days on Standard, 180 days on Enterprise.
Which plan the account is on is not recorded here, so both fault emails below say to read the
log within a day. On Free, logins made while the alert was down for longer are gone.

A code that is requested and never entered is not a login. Whether Access logs it is
unconfirmed, so treat the code email itself as the sign of it.

Two faults are mailed too, each at most once a day while it lasts:

- "Admin login alerts are not working" when the read fails twice in one run, for a dead token,
  a changed API, an answer that does not say `success`, or none within 30 seconds. A read that
  works again clears it, so the next failure is mailed at once.
- "Admin login alerts may be missing logins" when 10 pages do not reach the start of what a
  run reads. 25 is the smallest page the API's reference names, so that is 250 records or
  more. The records older than the last page are not read again. If service tokens or another
  application fill the log, narrow the read in `PATH` with the filters the check below
  confirms.

### Setup

1. In the Cloudflare dashboard, create an API token with the account permission
   "Access: Audit Logs Read" and nothing else.
2. Read the log once with it. The alert was built from Cloudflare's published schema and has
   not run against the live API, so this read is the check that it fits. With the token and the
   account id in your shell as `CF_ACCESS_LOG_TOKEN` and `ACCOUNT_ID`:

   ```sh
   curl -s -H "Authorization: Bearer $CF_ACCESS_LOG_TOKEN" \
     "https://api.cloudflare.com/client/v4/accounts/$ACCOUNT_ID/access/logs/access_requests?direction=desc&limit=100&until=$(date -u +%FT%TZ)" |
     jq '{success, records: (.result | length), apps: ([.result[]?.app_domain] | unique),
          actions: ([.result[]?.action] | unique),
          no_user_email: ([.result[]? | select((.user_email // "") == "")] | length)}'
   ```

   `success` must be `true`, which also shows the API takes the `until` the alert pages with.
   `apps` are the applications the alert will report. More than 25 `records` shows `limit=100`
   is honoured. A large `no_user_email` count means service tokens are filling the log, which
   is the case for narrowing the read. The alert drops `logout` and mails every other value in
   `actions` as a login, so an unexpected value there needs a look.
3. Store the token as the Worker secret:

   ```sh
   cd dovecote && bunx wrangler secret put CF_ACCESS_LOG_TOKEN
   ```

4. Check that `ACCESS_LOG_ACCOUNT_ID` in `dovecote/wrangler.toml` is the account that holds
   the Zero Trust organization.
5. Apply `infra/migrations/2026-12-25-access-logins-seen.sql`, or let the first run create the
   table, and deploy dovecote.

To check it, log in to the admin console. The email arrives after the next cron run. Until
the secret is set the alert does nothing and logs nothing.
