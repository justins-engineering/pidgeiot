#!/usr/bin/env python3
"""Attacks on signup and sign-in, run against the dev stack.

  python3 -m unittest scripts/test_signup_hardening.py

Skips unless the dev Kratos (infra/docker-compose.yml) answers on loopback, and refuses any
other Kratos. The `Api` tests also need `wrangler dev --env dev` and skip without it. Each run
leaves a few example.com accounts in the dev Kratos.
"""

import http.cookiejar
import json
import os
import re
import time
import unittest
import urllib.error
import urllib.parse
import urllib.request
import uuid

KRATOS = "http://127.0.0.1:4433"
KRATOS_ADMIN = "http://127.0.0.1:4434"
MAIL = "http://127.0.0.1:4437"
API = "http://127.0.0.1:8787"
# The dev dashboard's origin, which dovecote's CORS matches.
ORIGIN = "http://localhost:4455"
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

RUN = uuid.uuid4().hex[:8]
# Random per run, so the leaked-password check has nothing to find.
PASSWORD = uuid.uuid4().hex + "-Aa"

# Addresses on our own domain that are not the staging fixture. New ones each run, so one that
# got through before is not refused as a duplicate.
OURS = (
  f"admin-{RUN}@pidgeiot.com", f"Support-{RUN}@PidgeIoT.Com", f"a-{RUN}@mail.pidgeiot.com",
  f"a-{RUN}@x.y.pidgeiot.com", f" admin-{RUN}@pidgeiot.com", f'"admin-{RUN}"@pidgeiot.com',
  f"Staging-Catch+{RUN}@pidgeiot.com", f"xstaging-catch+{RUN}@pidgeiot.com",
  f"staging-catch+{RUN}@mail.pidgeiot.com",
)
# Spellings our rule does not match. Kratos has to refuse them as no address at all.
MALFORMED = (
  f"admin-{RUN}@pidgeiot.com.", f"admin-{RUN}@pidgeiot.com\n",
  f"staging-catch+{RUN}@pidgeiot.com\nadmin@pidgeiot.com",
)
# What Kratos says of an address the schema's `not` refuses, and of one it cannot parse.
OUR_DOMAIN = "not failed"
NO_ADDRESS = "Enter a valid email address"

# Routes that answer without a dashboard session by design.
OPEN_PREFIXES = ("/device/", "/internal/", "/demo/", "/.well-known/")
OPEN_ROUTES = {("POST", "/billing/webhook"), ("POST", "/feedback"), ("POST", "/contact"),
               ("POST", "/errors")}


class _NoRedirect(urllib.request.HTTPRedirectHandler):
  def redirect_request(self, *args, **kwargs):
    return None


class Browser:
  """One cookie jar that drives Kratos's self-service flows as JSON, as the dashboard does."""

  def __init__(self):
    self.jar = http.cookiejar.CookieJar()
    # Loopback only, so never through a proxy the environment names.
    self.opener = urllib.request.build_opener(
      urllib.request.ProxyHandler({}), _NoRedirect,
      urllib.request.HTTPCookieProcessor(self.jar))

  def call(self, method, url, body=None, headers=None):
    """Returns the status and the body, parsed when it is JSON."""
    sent = {"Accept": "application/json"}
    data = None
    if body is not None:
      data = json.dumps(body).encode()
      sent["Content-Type"] = "application/json"
    sent.update(headers or {})
    request = urllib.request.Request(url, data=data, method=method, headers=sent)
    try:
      with self.opener.open(request, timeout=120) as answer:
        status, text = answer.status, answer.read().decode()
    except urllib.error.HTTPError as refusal:
      status, text = refusal.code, refusal.read().decode()
    try:
      return status, json.loads(text)
    except ValueError:
      return status, text

  def flow(self, kind, native=False):
    return self.call("GET", f"{KRATOS}/self-service/{kind}/{'api' if native else 'browser'}")[1]

  def submit(self, kind, flow, fields):
    body = dict(fields)
    for node in flow["ui"]["nodes"]:
      if node["attributes"].get("name") == "csrf_token":
        body["csrf_token"] = node["attributes"]["value"]
    return self.call("POST", f"{KRATOS}/self-service/{kind}?flow={flow['id']}", body)

  def whoami(self):
    return self.call("GET", f"{KRATOS}/sessions/whoami")

  def has_session(self):
    return any(cookie.name == "ory_kratos_session" for cookie in self.jar)

  def cookie(self):
    return "; ".join(f"{cookie.name}={cookie.value}" for cookie in self.jar)


def address(label):
  return f"hardening-{RUN}-{label}@example.com"


def register(email, traits=None, native=False, extra=None):
  """Signs up through Kratos's profile and password steps. Returns the browser and the answer."""
  browser = Browser()
  traits = dict(traits or {}, email=email)
  flow = browser.flow("registration", native)
  status, body = browser.submit("registration", flow, {"method": "profile", "traits": traits})
  if isinstance(body, dict) and "ui" in body:
    fields = dict(extra or {}, method="password", password=PASSWORD, traits=traits)
    status, body = browser.submit("registration", body, fields)
  return browser, status, body


def created(body):
  return isinstance(body, dict) and "identity" in body


def email_errors(body):
  """What Kratos holds against the email field of a refused form."""
  nodes = body["ui"]["nodes"] if "ui" in body else []
  return [message["text"] for node in nodes
          if node["attributes"].get("name") == "traits.email" for message in node["messages"]]


def sign_in(email, native=False):
  browser = Browser()
  fields = {"method": "password", "identifier": email, "password": PASSWORD}
  status, body = browser.submit("login", browser.flow("login", native), fields)
  return browser, status, body


def admin(method, path, body=None):
  return Browser().call(method, KRATOS_ADMIN + path, body)


def is_verified(email):
  query = urllib.parse.urlencode({"credentials_identifier": email})
  identity = admin("GET", f"/admin/identities?{query}")[1][0]
  return identity["verifiable_addresses"][0]["verified"]


def verified_session(email):
  """A signed-in browser on an address the admin API marked verified."""
  identity = register(email)[2]["identity"]["id"]
  admin("PATCH", f"/admin/identities/{identity}",
        [{"op": "replace", "path": "/verifiable_addresses/0/verified", "value": True}])
  return sign_in(email)[0]


def move_address(browser, email):
  fields = {"method": "profile", "traits": {"email": email}}
  return browser.submit("settings", browser.flow("settings"), fields)


def addresses(browser):
  identity = browser.whoami()[1]["identity"]
  return [(entry["value"], entry["verified"]) for entry in identity["verifiable_addresses"]]


def mailed_code(email):
  """The newest six-digit code the dev mail catcher holds for `email`."""
  query = urllib.parse.urlencode({"pageNumber": 1, "to": email})
  for _ in range(40):
    items = Browser().call("GET", f"{MAIL}/mail?{query}")[1].get("mailItems") or []
    if items:
      newest = max(items, key=lambda item: item["dateSent"])
      return re.search(r"\b\d{6}\b", newest["subject"] + newest["body"]).group()
    time.sleep(0.25)
  raise AssertionError("no mail arrived at the dev mail catcher")


def verification_flow(browser, answer):
  """The verification flow a signup or a refused sign-in opened."""
  steps = answer.get("continue_with") or answer["error"]["details"]["continue_with"]
  flow = next(step["flow"]["id"] for step in steps if step["action"] == "show_verification_ui")
  return browser.call("GET", f"{KRATOS}/self-service/verification/flows?id={flow}")[1]


def api(method, path, cookie=None, body=None, headers=None):
  sent = {"Origin": ORIGIN}
  if cookie:
    sent["Cookie"] = cookie
  sent.update(headers or {})
  return Browser().call(method, API + path, body, sent)


def session_routes():
  """Every router path that wants a dashboard session, with its parameters filled in."""
  with open(os.path.join(ROOT, "dovecote", "src", "lib.rs"), encoding="utf-8") as source:
    text = source.read()
  routes = re.findall(r'\.(get|post|put|delete|patch)_async\(\s*"([^"]+)"', text)
  # A route written some other way would go untested without a word.
  written = re.findall(r'\.(?!options|or_else)\w+_async\(|\.(get|post|put|delete|patch|on)\(\s*"/',
                       text)
  # The two HEAD routes answer for open pages.
  if len(routes) + 2 != len(written):
    raise AssertionError("dovecote/src/lib.rs has a route this test cannot read")
  placeholder = str(uuid.uuid4())
  return [(method.upper(), re.sub(r":\w+", placeholder, path)) for method, path in routes
          if not path.startswith(OPEN_PREFIXES) and (method.upper(), path) not in OPEN_ROUTES]


def not_refused(routes, cookie):
  """The routes that answer anything but 401."""
  return [(method, path) for method, path in routes
          if api(method, path, cookie, {} if method in ("POST", "PUT") else None)[0] != 401]


def setUpModule():
  try:
    flow = Browser().flow("registration")
  except OSError as down:
    raise unittest.SkipTest("the dev Kratos is not up on 127.0.0.1:4433") from down
  # Production's Kratos listens on the same loopback port, under its public name.
  if not flow["ui"]["action"].startswith("http://localhost:4433/"):
    raise unittest.SkipTest("the Kratos on 127.0.0.1:4433 is not the dev one")


class Signup(unittest.TestCase):
  def test_signing_up_gives_no_session(self):
    browser, status, body = register(address("signup"))
    self.assertEqual(status, 200)
    self.assertTrue(created(body))
    self.assertNotIn("session", body)
    self.assertFalse(browser.has_session())
    self.assertEqual(browser.whoami()[0], 401)

  def test_signing_up_through_the_native_flow_gives_no_token(self):
    _, status, body = register(address("native"), native=True)
    self.assertEqual(status, 200)
    self.assertTrue(created(body))
    self.assertNotIn("session", body)
    self.assertNotIn("session_token", json.dumps(body))

  def test_signing_in_before_verifying_is_refused(self):
    email = address("early")
    register(email)
    for native in (False, True):
      browser, status, body = sign_in(email, native)
      self.assertEqual(status, 403)
      self.assertEqual(body["error"]["id"], "session_verified_address_required")
      self.assertNotIn("session_token", json.dumps(body))
      self.assertFalse(browser.has_session())
      self.assertEqual(browser.whoami()[0], 401)

  def test_the_mailed_code_verifies_and_signing_in_then_works(self):
    email = address("verify")
    browser, _, body = register(email)
    flow = verification_flow(browser, body)
    status, body = browser.submit("verification", flow,
                                  {"method": "code", "code": mailed_code(email)})
    self.assertEqual((status, body["state"]), (200, "passed_challenge"))
    # Proving the address signs nobody in, least of all the browser that signed up.
    self.assertFalse(browser.has_session())
    self.assertEqual(browser.whoami()[0], 401)
    browser, status, _ = sign_in(email)
    self.assertEqual(status, 200)
    self.assertEqual(addresses(browser), [(email, True)])

  def test_a_flow_stops_taking_codes_after_a_few_wrong_ones(self):
    email = address("guess")
    browser, _, body = register(email)
    flow = verification_flow(browser, body)
    code = mailed_code(email)
    for guess in range(1, 6):
      wrong = f"{(int(code) + guess) % 1000000:06d}"
      status, body = browser.submit("verification", flow, {"method": "code", "code": wrong})
      self.assertEqual((status, body["state"]), (200, "sent_email"))
    status, body = browser.submit("verification", flow, {"method": "code", "code": code})
    self.assertEqual(status, 410)
    self.assertEqual(body["error"]["id"], "self_service_flow_replaced")
    self.assertFalse(is_verified(email))

  def test_signup_cannot_set_its_own_verified_flag(self):
    email = address("flag")
    claimed = [{"value": email, "verified": True, "via": "email", "status": "completed"}]
    _, _, body = register(email, extra={"verifiable_addresses": claimed, "state": "active",
                                        "metadata_public": {"role": "admin"}})
    self.assertTrue(created(body))
    self.assertFalse(is_verified(email))
    self.assertIsNone(body["identity"].get("metadata_public"))

  def test_moving_the_address_in_settings_unverifies_it(self):
    first, second = address("before"), address("after")
    browser = verified_session(first)
    self.assertEqual(addresses(browser), [(first, True)])
    self.assertEqual(move_address(browser, second)[0], 200)
    self.assertEqual(addresses(browser), [(second, False)])
    # Moving back does not bring the old proof with it.
    self.assertEqual(move_address(browser, first)[0], 200)
    self.assertEqual(addresses(browser), [(first, False)])


class AddressRule(unittest.TestCase):
  def test_our_own_domain_is_refused_at_signup(self):
    for emails, reason in ((OURS, OUR_DOMAIN), (MALFORMED, NO_ADDRESS)):
      for email in emails:
        with self.subTest(email=email):
          _, status, body = register(email)
          self.assertEqual(status, 400)
          self.assertIn(reason, email_errors(body))

  def test_the_staging_fixture_still_signs_up(self):
    self.assertTrue(created(register(f"staging-catch+hardening-{RUN}@pidgeiot.com")[2]))

  def test_an_address_cannot_move_to_our_domain_in_settings(self):
    email = address("settings")
    browser = verified_session(email)
    for ours in (f"admin-{RUN}@pidgeiot.com", f"a-{RUN}@mail.pidgeiot.com"):
      status, body = move_address(browser, ours)
      self.assertEqual((status, email_errors(body)), (400, [OUR_DOMAIN]))
    self.assertEqual(addresses(browser), [(email, True)])

  def test_a_trait_the_schema_does_not_name_is_refused(self):
    self.assertTrue(created(register(address("trait"), {"name": {"first": "A"}})[2]))
    for label, traits in (("top", {"role": "admin"}),
                          ("name", {"name": {"first": "A", "role": "admin"}})):
      _, status, body = register(address("trait-" + label), traits)
      self.assertEqual(status, 400)
      self.assertIn('"role" not allowed', json.dumps(body["ui"]["nodes"]).replace("\\", ""))


class Api(unittest.TestCase):
  """What dovecote does with those sessions. Needs `wrangler dev --env dev`."""

  @classmethod
  def setUpClass(cls):
    try:
      api("GET", "/.well-known/security.txt")
    except OSError as down:
      raise unittest.SkipTest("wrangler dev is not up on 127.0.0.1:8787") from down

  def test_no_route_serves_a_session_whose_address_is_unproven(self):
    browser = verified_session(address("moved"))
    self.assertEqual(api("GET", "/flocks", browser.cookie())[0], 200)
    move_address(browser, address("moved-to"))
    self.assertEqual(browser.whoami()[0], 200)
    routes = session_routes()
    self.assertGreater(len(routes), 50)
    self.assertEqual(not_refused(routes, browser.cookie()), [])
    # Kratos still knows the session, so the refusals were about the address.
    self.assertEqual(browser.whoami()[0], 200)

  def test_a_mistyped_address_can_be_corrected_and_proven(self):
    right = address("right")
    browser = verified_session(address("typo-from"))
    self.assertEqual(move_address(browser, address("typo"))[0], 200)
    self.assertEqual(api("GET", "/flocks", browser.cookie())[0], 401)
    # The way back takes no shortcut around the address rule.
    status, body = move_address(browser, f"admin-{RUN}@pidgeiot.com")
    self.assertEqual((status, email_errors(body)), (400, [OUR_DOMAIN]))
    status, body = move_address(browser, right)
    self.assertEqual(status, 200)
    flow = verification_flow(browser, body)
    status, body = browser.submit("verification", flow,
                                  {"method": "code", "code": mailed_code(right)})
    self.assertEqual((status, body["state"]), (200, "passed_challenge"))
    self.assertEqual(api("GET", "/flocks", browser.cookie())[0], 200)

  def test_no_session_route_answers_without_a_session(self):
    routes = session_routes()
    self.assertGreater(len(routes), 50)
    self.assertEqual(not_refused(routes, None), [])


if __name__ == "__main__":
  unittest.main()
