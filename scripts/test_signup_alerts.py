#!/usr/bin/env python3
"""Attacks on the signup alert hook and the feedback route, run against `wrangler dev --env dev`.

  python3 -m unittest scripts/test_signup_alerts.py

Skips without the dev dovecote on loopback. The secret checks need `KRATOS_HOOK_SECRET` in
`dovecote/.dev.vars`. With `OPS_ALERT_EMAIL` there too, each run queues two signup alerts, reads
them back from the dev Postgres container, empties `feedback_hours` there and sends about 70
feedback mails, which wrangler writes to files.
"""

import glob
import json
import os
import subprocess
import time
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


def signup(email="alert-check@example.com"):
  return {"identity_id": str(uuid.uuid4()), "email": email}


def sql(query):
  """Runs a statement in the dev Postgres itself."""
  service = "label=com.docker.compose.service=postgresd"
  found = subprocess.run(["docker", "ps", "-qf", service],
                         capture_output=True, check=True, text=True)
  psql = ["docker", "exec", found.stdout.split()[0], "psql", "-U", "kratos", "-d", "dovecote",
          "-Atc", query]
  return subprocess.run(psql, capture_output=True, check=True, text=True).stdout.strip()


def queued_flag(identity_id):
  """The flag `signup_events` holds for an account."""
  return sql("SELECT coalesce(flag, 'none') FROM signup_events "
             f"WHERE identity_id = '{identity_id}'")


def mailed_since(start, text):
  """How many mails wrangler wrote from `start` on hold `text`."""
  paths = glob.glob(os.path.join(ROOT, "dovecote", ".wrangler", "tmp", "email", "**", "*.txt"),
                    recursive=True)
  mails = 0
  for path in paths:
    if os.path.getmtime(path) >= start:
      with open(path, encoding="utf-8") as mail:
        mails += text in mail.read()
  return mails


def post_from_anywhere(message):
  """Posts feedback from an address nobody has used, and returns the status."""
  run = uuid.uuid4().hex
  address = {"CF-Connecting-IP": f"2001:db8:{run[:4]}:{run[4:8]}::1"}
  return call("POST", "/feedback", {"message": message, "page_context": "/"}, address)[0]


def setUpModule():
  try:
    call("GET", "/.well-known/security.txt")
  except OSError as down:
    raise unittest.SkipTest("wrangler dev is not up on 127.0.0.1:8787") from down


class SignupHook(unittest.TestCase):
  def setUp(self):
    self.secret = dev_var("KRATOS_HOOK_SECRET")
    if not self.secret:
      self.skipTest("dovecote/.dev.vars holds no KRATOS_HOOK_SECRET")
    # A 400 is past the secret check. Without it every 403 below could be a server with no secret.
    self.assertEqual(self.post([], self.secret)[0], 400)

  def post(self, body, secret):
    return call("POST", "/internal/signup", body, {"X-Kratos-Hook-Secret": secret})

  def test_a_caller_without_the_secret_is_refused(self):
    for secret in (None, "", "wrong"):
      headers = {} if secret is None else {"X-Kratos-Hook-Secret": secret}
      # Never 401, which the dashboard reads as its own session ending.
      self.assertEqual(call("POST", "/internal/signup", signup(), headers)[0], 403)

  def test_the_secret_counts_only_in_its_header_and_whole(self):
    secret = self.secret
    for headers in ({"X-Kratos-Hook-Secret": secret[:-1]},
                    {"X-Kratos-Hook-Secret": secret + "x"},
                    {"X-Kratos-Hook-Secret": secret.swapcase()},
                    {"Authorization": "Bearer " + secret},
                    {"Cookie": "X-Kratos-Hook-Secret=" + secret}):
      self.assertEqual(call("POST", "/internal/signup", signup(), headers)[0], 403)

  def test_a_bad_body_is_refused(self):
    for body in ({"email": "a@b.io"}, {"identity_id": "x", "email": "a@b.io"},
                 {"identity_id": str(uuid.uuid4())}):
      self.assertEqual(self.post(body, self.secret)[0], 400)

  def test_a_signup_is_queued_with_its_flag(self):
    if not dev_var("OPS_ALERT_EMAIL"):
      # With no recipient no digest is mailed, so the route stores nothing.
      self.assertEqual(self.post(signup(), self.secret), (200, "ignored"))
      self.skipTest("dovecote/.dev.vars holds no OPS_ALERT_EMAIL, so nothing is queued")
    for email, flag in (("a@example.com", "placeholder domain"), ("jane@acme.io", "none")):
      account = signup(email)
      self.assertEqual(self.post(account, self.secret), (200, "recorded"))
      self.assertEqual(queued_flag(account["identity_id"]), flag)


class Feedback(unittest.TestCase):
  def setUp(self):
    self.empty_hours()
    self.addCleanup(self.empty_hours)

  def empty_hours(self):
    # The table is absent until dovecote's first feedback post on an older dev database.
    if dev_var("OPS_ALERT_EMAIL") and sql("SELECT to_regclass('feedback_hours')"):
      sql("DELETE FROM feedback_hours")

  def fill_the_hour(self):
    if not dev_var("OPS_ALERT_EMAIL"):
      self.skipTest("dovecote/.dev.vars holds no OPS_ALERT_EMAIL, so no feedback is counted")
    # The posts must share one clock hour.
    left = 3600 - time.time() % 3600
    if left < 60:
      time.sleep(left + 1)
    answers = [post_from_anywhere("fill the hour") for _ in range(33)]
    self.assertEqual(answers, [202] * 30 + [503] * 3)

  def test_an_hour_takes_thirty_posts_from_everyone_together(self):
    start = time.time()
    self.fill_the_hour()
    self.assertEqual(mailed_since(start, "fill the hour"), 30)
    self.assertEqual(mailed_since(start, "mailed 30 feedback posts this hour"), 1)
    sql("UPDATE feedback_hours SET hour = hour - interval '1 hour'")
    self.assertEqual(post_from_anywhere("next hour"), 202)

  def test_a_failed_count_lets_a_post_through(self):
    self.fill_the_hour()
    sql("ALTER TABLE feedback_hours RENAME TO feedback_hours_away")
    try:
      self.assertEqual(post_from_anywhere("no count"), 202)
    finally:
      sql("ALTER TABLE feedback_hours_away RENAME TO feedback_hours")

  def test_one_address_is_limited(self):
    post = {"message": "limit check", "page_context": "/"}
    # `wrangler dev` believes this header, which Cloudflare sets itself in production. New
    # addresses each run, so an earlier one has spent nothing.
    run = uuid.uuid4().hex
    one, other = ({"CF-Connecting-IP": f"2001:db8:{run[i:i + 4]}:{run[i + 4:i + 8]}::1"}
                  for i in (0, 8))
    # The dev limiter's windows start on the minute, and the posts must share one.
    left = 60 - time.time() % 60
    if left < 10:
      time.sleep(left + 1)
    answers = [call("POST", "/feedback", post, one)[0] for _ in range(7)]
    self.assertEqual(answers, [202] * 5 + [429] * 2)
    self.assertEqual(call("POST", "/feedback", post, other)[0], 202)


if __name__ == "__main__":
  unittest.main()
