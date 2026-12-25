# Activity alerts

What dovecote mails `OPS_ALERT_EMAIL` when something unusual happens to the platform, and the
setup each alert needs. All three are off wherever `OPS_ALERT_EMAIL` is unset, which is
everywhere but production.

| Alert | Source | Mailed |
|---|---|---|
| New accounts | Kratos's after-registration web hook | At most one email per 5 minutes |
| Feedback sent straight to the API | `POST /feedback` | With the feedback email itself |
| Cloudflare Access logins | Access's authentication log | At most one email per 5 minutes |

None of them mails or stores a visitor's address. The privacy policy keeps addresses in web
logs for 7 days, and the alerts stay inside that: a feedback alert names the Cloudflare Ray
ID, which finds the request and its address in the Worker's logs. The Access login alert does
name an address, the one that logged in to our own admin console. That is ours or an
intruder's, never a customer's, and Cloudflare keeps it in the Access log for six months
either way.

## New accounts

Kratos posts every registration to `POST /internal/signup`. dovecote queues it in
`signup_events`, and the 5-minute cron mails the oldest 40 as one email and deletes exactly
those rows (`helpers/signups.rs`). So one signup is one email within 5 minutes.

Every account is named in some email. When more than 40 wait, the email says how many are
left and the next runs mail them in the order they registered, so a flood cannot push an
address out unseen. It can delay one: a thousand signups take about two hours to mail.

An address at one of our own domains or at a placeholder domain (`example.com`, `.test`, and
the other names RFC 2606 reserves) is marked and listed before the others in its email,
because nobody outside can verify an account there. Five or more accounts waiting make the
subject "Signup burst". The rules are `capsules::signups::signup_flag` and
`format_signup_digest`.

An account is mailed when it registers, before it verifies its address. That is the point: a
registration that never verifies is the one worth seeing.

### Setup

1. Apply `infra/migrations/2026-12-25-signup-events.sql`, or let the first hook create the
   table.
2. Deploy dovecote.
3. On the VPS, copy `schemas/kratos/hooks/signup.jsonnet` to `/opt/kratos/hooks/`.
4. In `/opt/kratos/kratos.yml`, add this hook to `registration.after.hooks` and to
   `registration.after.password.hooks`, after the consent hook in each. Kratos picks one list
   per method and does not merge them, so it must be in both. In the password list it goes
   before `show_verification_ui`, which redirects. `<SECRET>` is the value the consent hook
   already carries.

   ```yaml
   - hook: web_hook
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

5. `sudo systemctl restart kratos`, then confirm `http://127.0.0.1:4433/health/ready`
   answers 200.

To check it, register a throwaway account. The email arrives after the next cron run.

## Feedback sent straight to the API

The site's form always sends the page path, and a browser can only post JSON to the API from
the site's own origin. A `POST /feedback` with no page path or another `Origin` therefore did
not come from the form. Its email's subject ends "sent straight to the API" and its body adds
the caller's country, network, and Ray ID.

To find the caller's address, search the dovecote Worker's logs for the Ray ID within 7
days. The route logs the address on the same line.

The route also takes 5 posts a minute per address (`FEEDBACK_LIMITER`), since each accepted
post is an email. No setup beyond the deploy.

## Cloudflare Access logins

Access guards `kratos-admin.pidgeiot.com`, where one login can read every identity and mint a
recovery link for any account. Cloudflare mails a login code when one is requested but says
nothing when a login succeeds. The cron reads the last 15 minutes of Access's authentication
log on every run and mails each login it has not mailed before, allowed or blocked
(`helpers/access_logins.rs`). `access_logins_seen` holds the Ray ID and time of each mailed
login for a day.

One read returns at most 100 records. An email built from a full read says older logins may be
missing, because a run of blocked attempts could otherwise push a real login out of it. When
the read itself fails, for a dead token or a changed API, ops gets "Admin login alerts are not
working" once a day until it succeeds.

A code that is requested and never entered is not a login. Whether Access logs it is
unconfirmed, so treat the code email itself as the sign of it.

### Setup

1. In the Cloudflare dashboard, create an API token with the account permission
   "Access: Audit Logs Read" and nothing else.
2. Store it as the Worker secret:

   ```sh
   cd dovecote && bunx wrangler secret put CF_ACCESS_LOG_TOKEN
   ```

3. Check that `ACCESS_LOG_ACCOUNT_ID` in `dovecote/wrangler.toml` is the account that holds
   the Zero Trust organization.
4. Apply `infra/migrations/2026-12-25-access-logins-seen.sql`, or let the first run create the
   table, and deploy dovecote.

To check it, log in to the admin console. The email arrives after the next cron run. Until
the secret is set the alert does nothing and logs nothing.
