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

Nobody on the list is locked out. At the next sign-in Kratos mails a code and
shows the verification page, and a session that is already open is sent there
by the dashboard. Password recovery by mail also verifies the address.

Verify these by hand first, because nothing mails them a code:

- A standing fixture the e2e suites re-enter with an admin recovery link. An
  admin link verifies nothing, so its session would get 401 from the API.

```sh
curl -s -X PATCH -H 'Content-Type: application/json' \
  -d '[{"op":"replace","path":"/verifiable_addresses/0/verified","value":true}]' \
  http://127.0.0.1:4434/admin/identities/<id>
```

The schema applies to stored identities on their next settings save, so list
the addresses it would refuse:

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
```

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

Remove the account afterwards with `scripts/purge-identities.py`.

## Rollback

Reverse order. Restore the two hook lists and the old schema, restart Kratos,
then roll back dovecote, then fancier.

## What it changes for tests

A run that signs up an account gets no session until the address is verified.
It reads the code from the mail catcher, or marks the address verified through
the admin API as above. `scripts/nidd-synthetic.sh` does the second.
