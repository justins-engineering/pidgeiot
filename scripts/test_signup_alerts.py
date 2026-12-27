#!/usr/bin/env python3
"""Attacks on the signup alert hook and the feedback route, run against `wrangler dev --env dev`.

  python3 -m unittest scripts/test_signup_alerts.py

Skips without the dev dovecote on loopback. The secret checks need `KRATOS_HOOK_SECRET` in
`dovecote/.dev.vars`. With `OPS_ALERT_EMAIL` there too, each run queues one signup alert and sends
up to five feedback mails.
"""

import json
import os
import unittest
import urllib.error
import urllib.request
import uuid

API = "http://127.0.0.1:8787"
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def call(method, path, body=None, headers=None):
  """Returns the status and the text."""
  data = None if body is None else json.dumps(body).encode()
  sent = {"Content-Type": "application/json", **(headers or {})}
  request = urllib.request.Request(API + path, data=data, method=method, headers=sent)
  # Loopback only, so never through a proxy the environment names.
  opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
  try:
    with opener.open(request, timeout=60) as answer:
      return answer.status, answer.read().decode()
  except urllib.error.HTTPError as refusal:
    return refusal.code, refusal.read().decode()


def dev_var(name):
  try:
    with open(os.path.join(ROOT, "dovecote", ".dev.vars"), encoding="utf-8") as dev_vars:
      return next((line.split("=", 1)[1].strip().strip("\"'") for line in dev_vars
                   if line.startswith(name + "=")), "")
  except OSError:
    return ""


def signup():
  return {"identity_id": str(uuid.uuid4()), "email": "alert-check@example.com"}


def setUpModule():
  try:
    call("GET", "/.well-known/security.txt")
  except OSError as down:
    raise unittest.SkipTest("wrangler dev is not up on 127.0.0.1:8787") from down


class SignupHook(unittest.TestCase):
  def test_a_caller_without_the_secret_is_refused(self):
    for secret in (None, "", "wrong"):
      headers = {} if secret is None else {"X-Kratos-Hook-Secret": secret}
      # Never 401, which the dashboard reads as its own session ending.
      self.assertEqual(call("POST", "/internal/signup", signup(), headers)[0], 403)

  def test_the_secret_counts_only_in_its_header_and_whole(self):
    secret = dev_var("KRATOS_HOOK_SECRET")
    if not secret:
      self.skipTest("dovecote/.dev.vars holds no KRATOS_HOOK_SECRET")
    for headers in ({"X-Kratos-Hook-Secret": secret[:-1]},
                    {"X-Kratos-Hook-Secret": secret.swapcase()},
                    {"Authorization": "Bearer " + secret},
                    {"Cookie": "X-Kratos-Hook-Secret=" + secret}):
      self.assertEqual(call("POST", "/internal/signup", signup(), headers)[0], 403)

  def test_the_secret_is_accepted_and_a_bad_body_is_refused(self):
    secret = dev_var("KRATOS_HOOK_SECRET")
    if not secret:
      self.skipTest("dovecote/.dev.vars holds no KRATOS_HOOK_SECRET")
    headers = {"X-Kratos-Hook-Secret": secret}
    # With no recipient no digest is mailed, so the route stores nothing.
    answer = "recorded" if dev_var("OPS_ALERT_EMAIL") else "ignored"
    self.assertEqual(call("POST", "/internal/signup", signup(), headers), (200, answer))
    for body in ({"email": "a@b.io"}, {"identity_id": "x", "email": "a@b.io"}, []):
      self.assertEqual(call("POST", "/internal/signup", body, headers)[0], 400)


class Feedback(unittest.TestCase):
  def test_one_address_is_limited(self):
    post = {"message": "limit check", "page_context": "/"}
    answers = [call("POST", "/feedback", post)[0] for _ in range(7)]
    self.assertIn(429, answers)
    self.assertLessEqual(set(answers), {202, 429})


if __name__ == "__main__":
  unittest.main()
