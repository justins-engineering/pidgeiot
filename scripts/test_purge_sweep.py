"""Unit tests for the purge's sweep of one database for one account.

  python3 -m unittest scripts/test_purge_sweep.py

Pure functions only: nothing here opens a socket, a database or a shell. What the sweep must
take is step 6 of docs/infra/account-deletion.md.
"""

import importlib.util
import os
import re
import unittest

_SPEC = importlib.util.spec_from_file_location(
  "purge_identities",
  os.path.join(os.path.dirname(os.path.abspath(__file__)), "purge-identities.py"))
purge = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(purge)

ACCOUNT = "11111111-1111-1111-1111-111111111111"
ADDRESS = "fixture@example.com"

SWEPT_TABLES = {
  "consent_events", "signup_events", "contact_submissions", "billing_usage_periods",
  "billing_meter_reports", "organization_members", "organization_invites", "pigeon_acl",
  "error_events", "dashboard_state", "dashboards", "flocks",
}


def plan(empty_envs=(), deleted_orgs=None):
  return {"id": ACCOUNT, "email": ADDRESS, "steps": [], "holds": [], "notes": [],
          "empty_envs": list(empty_envs), "deleted_orgs": deleted_orgs or {}}


def written_tables(sql):
  return re.findall(r"\b(?:DELETE\s+FROM|UPDATE)\s+(\w+)", sql)


def consent_statement(sql):
  return "\n".join(part for part in sql.split(";") if "consent_events" in part)


class SweepOfOneDatabase(unittest.TestCase):
  class FakeDb:
    def __init__(self, name="staging", rules=False):
      self.name, self.rules, self.scripts = name, rules, []

    def has_rule_tables(self):
      return self.rules

    def rows(self, sql, **_params):
      return [["0"]] if sql.startswith("SELECT count(*)") else []

    def count(self, _sql, **_params):
      return 0

    def script(self, sql, **params):
      self.scripts.append((sql, params))
      return []

  identity = {"id": ACCOUNT, "email": ADDRESS}

  def test_an_account_with_rows_is_swept_from_every_table_in_one_transaction(self):
    db = self.FakeDb(rules=False)
    status = purge.sweep_database(db, self.identity, plan(), "fixture")
    self.assertEqual(status, "applied")
    self.assertEqual(len(db.scripts), 1)
    sql = db.scripts[0][0]
    self.assertEqual(set(written_tables(sql)), SWEPT_TABLES)
    # psql refuses two statements that run together, and the sweep would write nothing.
    *statements, after_the_last = sql.split(";")
    self.assertEqual(after_the_last.strip(), "")
    for statement in statements:
      self.assertEqual(len(written_tables(statement)), 1, statement)

  def test_rule_usage_goes_in_the_same_transaction_where_the_rule_tables_exist(self):
    db = self.FakeDb(rules=True)
    status = purge.sweep_database(db, self.identity, plan(), "fixture")
    self.assertEqual(status, "applied")
    self.assertEqual(len(db.scripts), 1)
    self.assertEqual(set(written_tables(db.scripts[0][0])), SWEPT_TABLES | {"rule_usage"})

  def test_the_sweep_is_given_the_account_and_the_orgs_deleted_in_this_environment(self):
    cases = [
      ("staging", {"staging": ["o1", "o2"], "prod": ["o3"]}, "{o1,o2}"),
      ("prod", {"staging": ["o1", "o2"], "prod": ["o3"]}, "{o3}"),
      ("staging", {"staging": [], "prod": ["o3"]}, "{}"),
      ("staging", {"prod": ["o3"]}, "{}"),
    ]
    for env, deleted_orgs, orgs in cases:
      db = self.FakeDb(env)
      purge.sweep_database(db, self.identity, plan(deleted_orgs=deleted_orgs), "fixture")
      self.assertEqual(len(db.scripts), 1)
      _sql, bindings = db.scripts[0]
      self.assertEqual(bindings["id"], ACCOUNT)
      self.assertEqual(bindings["email"], ADDRESS)
      self.assertEqual(bindings["orgs"], orgs, (env, deleted_orgs))

  def test_only_erasure_mode_leaves_the_acceptance_of_the_terms(self):
    fixture, erasure = self.FakeDb(), self.FakeDb()
    purge.sweep_database(fixture, self.identity, plan(), "fixture")
    purge.sweep_database(erasure, self.identity, plan(), "erasure")
    self.assertEqual((len(fixture.scripts), len(erasure.scripts)), (1, 1))
    exclusion = r"\bpurpose\s*(<>|!=)\s*'terms_of_service'"
    self.assertRegex(consent_statement(erasure.scripts[0][0]), exclusion)
    taken = consent_statement(fixture.scripts[0][0])
    self.assertIn("DELETE FROM consent_events", taken)
    self.assertNotIn("terms_of_service", taken)

  def test_only_an_environment_the_plan_found_empty_is_left_unwritten(self):
    for env, other in (("staging", "prod"), ("prod", "staging")):
      empty = self.FakeDb(env)
      status = purge.sweep_database(empty, self.identity, plan(empty_envs=[env]), "fixture")
      self.assertEqual(status, "nothing-to-sweep", env)
      self.assertEqual(empty.scripts, [], env)

      swept = self.FakeDb(env)
      status = purge.sweep_database(swept, self.identity, plan(empty_envs=[other]), "fixture")
      self.assertEqual(status, "applied", env)
      self.assertEqual(len(swept.scripts), 1, env)

  def test_an_account_with_no_address_is_swept_with_one_that_matches_nobody(self):
    db = self.FakeDb()
    status = purge.sweep_database(db, {"id": ACCOUNT, "email": ""}, plan(), "fixture")
    self.assertEqual(status, "applied")
    self.assertEqual(len(db.scripts), 1)
    stand_in = db.scripts[0][1]["email"]
    self.assertNotEqual(stand_in.strip(), "")
    self.assertNotIn("@", stand_in)
