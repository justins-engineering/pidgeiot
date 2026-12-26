# Production Kratos: require a verified email (owner-applied)

An account is unusable until its address is verified. Three layers enforce it,
and the dev config (`schemas/kratos/kratos.yml`) already carries the Kratos part:

- **Kratos, login.** The `require_verified_address` hook refuses to sign in an
  identity with no verified address. It sends a fresh code and shows the
  verification page instead.
- **Kratos, signup.** The password method no longer runs the `session` hook, so
  signing up creates no session. The person verifies, then signs in.
- **dovecote.** `require_auth_session` answers 401 to a session whose identity
  has no verified address. This covers what the login hook cannot: an address
  changed in settings, and a session from an admin recovery link.

fancier sends a signed-in but unverified person to the verification page.
That page names the account's address and offers to change it, so a typo
saved in settings does not lock the account. Kratos allows the change only
within `privileged_session_max_age` of the last sign-in. After that the
person has to write to support, and the address is corrected in the admin UI.
The page also carries the sign-out button, since every other page sends that
person back to it.

The schema change in the same release refuses a signup on `pidgeiot.com` or a
subdomain of it, except `staging-catch` and its `+tag` forms, which the staging
fixtures use.

## Before applying: who has never verified

On the VPS:

```sh
curl -s 'http://127.0.0.1:4434/admin/identities?page_size=500' |
  jq -r '.[] | select(all(.verifiable_addresses[]?; .verified | not))
    | [.id, .traits.email, .state, .created_at] | @tsv'
```

One page holds 500 identities. Past that, follow the `Link` header.

Anyone on the list who reads mail at their address gets back in alone. At the
next sign-in Kratos mails a code and shows the verification page, and a session
that is already open is sent there by the dashboard. Password recovery by mail
also verifies the address.

Someone whose stored address is wrong is locked out, because the code goes to
another mailbox. Read the list for typos, and check anyone in a paying or
comped org first. In the production dovecote database, with the ids from the
list:

```sql
SELECT m.user_id, m.role, o.name, o.subscription_status, o.comp_plan
  FROM organization_members m JOIN organizations o ON o.id = m.org_id
 WHERE m.user_id IN ('<id>', '<id>')
   AND (o.stripe_customer_id IS NOT NULL OR o.comp_plan IS NOT NULL);
```

Confirm the right address with the person, then correct it before the change
goes live. They sign in with the new address from then on, and the next sign-in
mails its code there.

```sh
curl -s -X PATCH -H 'Content-Type: application/json' \
  -d '[{"op":"replace","path":"/traits/email","value":"<address>"}]' \
  http://127.0.0.1:4434/admin/identities/<id>
```

Kratos checks every stored trait on an admin write, so this command and the next
answer 400 for an account that still stores a key the schema dropped, such as
`subscribed`. List those accounts and the keys in the way:

```sh
curl -s 'http://127.0.0.1:4434/admin/identities?page_size=500' |
  jq -r '.[]
    | [ (.traits | keys[] | select(IN("email", "phone", "name", "marketing_emails") | not)
          | "/traits/" + .),
        (.traits.name // {} | keys[] | select(IN("first", "last") | not)
          | "/traits/name/" + .) ] as $dropped
    | select($dropped != [])
    | [.id, .traits.email, ($dropped | join(" "))] | @tsv'
```

For an account on that list, put `{"op":"remove","path":"<key>"}` first in the
same patch, once per key. Leave it out for any other account, because removing
a key that is not there is an error. Verifying by mailed code and
signing in are not affected by such a key.

Verify these by hand first, because nothing mails them a code:

- A standing fixture the e2e suites re-enter with an admin recovery link. An
  admin link verifies nothing, so its session would get 401 from the API.

```sh
curl -s -X PATCH -H 'Content-Type: application/json' \
  -d '[{"op":"replace","path":"/verifiable_addresses/0/verified","value":true}]' \
  http://127.0.0.1:4434/admin/identities/<id>
```

The schema applies to a stored identity on its next write: a settings save, or
any admin `PUT` or `PATCH`, the one above included. Deactivating an account it
refuses then answers 400 too, and only deleting it still works. List the
addresses it would refuse, and settle them before copying it:

```sh
curl -s 'http://127.0.0.1:4434/admin/identities?page_size=500' |
  jq -r '.[] | select(.traits.email
      | test("@([a-z0-9-]+\\.)*pidgeiot\\.com$"; "i")
        and (test("^staging-catch(\\+[a-z0-9._-]+)?@pidgeiot\\.com$") | not))
    | [.id, .traits.email, .state] | @tsv'
```

## The diff

Against `/opt/kratos/kratos.yml` (`selfservice.flows`):

```diff
     login:
       after:
+        hooks:
+          - hook: require_verified_address
```

Kratos runs one hook list per method: the method's own if it has one, this
global list otherwise. If production has a list under `login.after.password`,
`login.after.passkey` or `login.after.code`, add the hook to that list too.

```diff
     registration:
       after:
         password:
           hooks:
             - *consent_registration_hook_entry
-            - hook: session
             - hook: show_verification_ui
+        passkey:
+          hooks:
+            - *consent_registration_hook_entry
+            - hook: show_verification_ui
```

Without the `passkey` list, someone who signs up with a passkey lands on the
login page and never sees where to enter the code. Kratos does not accept
`show_verification_ui` in the global list.

```diff
     settings:
       after:
         profile:
           hooks:
             - hook: web_hook
               ...
+            - hook: show_verification_ui
```

With it, the reply to an address change names the verification flow Kratos
opened, and the dashboard's address form goes straight to its code entry.
Without it the form still works and the person asks for a second code.

The form posts JSON to Kratos from the dashboard's origin, so
`serve.public.cors` must list `POST` in `allowed_methods` and `Content-Type`
in `allowed_headers`.

Then copy `schemas/kratos/identity.user.schema.json` over
`/opt/kratos/identity.user.schema.json`.

## Order

One Kratos serves staging and production, so each step covers both.

1. Deploy fancier. With the old backend it only adds the redirect to the
   verification page.
2. Deploy dovecote. An old fancier with the new dovecote would bounce an
   unverified session between the dashboard and the login page.
3. Edit `kratos.yml`, copy the schema, `sudo systemctl restart kratos`, and
   confirm `http://127.0.0.1:4433/health/ready` answers 200.

## Verify

With a `staging-catch+<tag>@pidgeiot.com` address on the staging dashboard:

1. Sign up. The verification page opens and the dashboard does not.
2. Sign in before verifying. The verification page opens again and a second
   code arrives.
3. Enter the code, then sign in. The dashboard opens and its lists load.
4. Sign up as `anything@pidgeiot.com`. Kratos refuses the address.
5. Signed in, save a different address in settings. The next page is the
   verification page, and it names the new address. Open "Wrong address?",
   enter another one, and the code entry for that address opens. Enter the
   code and the dashboard is back.

Remove the account afterwards with `scripts/purge-identities.py`.

## Rollback

Reverse order. Restore the two hook lists and the old schema, restart Kratos,
then roll back dovecote, then fancier.

## Not covered

Each refused sign-in mails a new code, and nothing in this repo limits
requests to `auth.pidgeiot.com`. A Cloudflare rate limiting rule on
`/self-service/*` is the place for that.

## What it changes for tests

A run that signs up an account gets no session until the address is verified.
It reads the code from the mail catcher, or marks the address verified through
the admin API as above. `scripts/nidd-synthetic.sh` does the second.
