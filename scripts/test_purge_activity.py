#!/usr/bin/env python3
"""Tests that deleting an account clears its address from organization_activity.

Written from docs/infra/account-deletion.md, without the script. Each test makes its own database,
so it needs a Postgres whose user may create one: PURGE_TEST_PG=postgres://user@host:port
"""
import os
import re
import subprocess
import unittest
import uuid
from pathlib import Path
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parent.parent
SERVER = os.environ.get('PURGE_TEST_PG')

GONE = 'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa'
STAYS = 'bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb'
ORG = '11111111-1111-4111-8111-111111111111'
ADDRESS = 'gone@example.com'


def remove_account(pg, account_id, address, apply=True):
  """Runs the account removal's sweep and proof on one database.

  `pg` holds the PG* variables of that database. Whether there is anything to sweep is the script's
  own choice, as in a full run. Returns whether the run would go on to delete the identity.
  """
  import importlib.util
  from urllib.parse import quote

  spec = importlib.util.spec_from_file_location(
    'purge_identities', ROOT / 'scripts/purge-identities.py')
  purge = importlib.util.module_from_spec(spec)
  spec.loader.exec_module(purge)
  user, password, host, port, database = (
    quote(pg[name], safe='')
    for name in ('PGUSER', 'PGPASSWORD', 'PGHOST', 'PGPORT', 'PGDATABASE'))
  db = purge.Database('test', f'postgres://{user}:{password}@{host}:{port}/{database}')
  identity = {'id': account_id, 'email': address}

  found = purge.inventory(db, identity)
  options = {'delete_envs': [db.name], 'orphan_stripe': False}
  plan = purge.plan_identity(identity, {db.name: found}, options)
  # A held account is left alone, and a dry run ends at the plan.
  if plan['holds'] or not apply:
    return False
  purge.sweep_database(db, identity, plan, 'fixture')
  return not purge.verify_rows(identity, plan, {db.name: db})


def holds_rows(pg, account_id, address):
  """Whether the script's inventory finds rows of the account in one database.

  This is what makes a run sweep a selected database, and hold the account over an unselected one.
  """
  import importlib.util
  from urllib.parse import quote

  spec = importlib.util.spec_from_file_location(
    'purge_identities', ROOT / 'scripts/purge-identities.py')
  purge = importlib.util.module_from_spec(spec)
  spec.loader.exec_module(purge)
  user, password, host, port, database = (
    quote(pg[name], safe='')
    for name in ('PGUSER', 'PGPASSWORD', 'PGHOST', 'PGPORT', 'PGDATABASE'))
  db = purge.Database('test', f'postgres://{user}:{password}@{host}:{port}/{database}')
  identity = {'id': account_id, 'email': address}

  return not purge.is_empty(purge.inventory(db, identity))


def psql(pg, sql):
  done = subprocess.run(
    ['psql', '-X', '-qAt', '-F', '|', '-v', 'ON_ERROR_STOP=1'],
    input=sql, env={**os.environ, **pg}, capture_output=True, text=True, timeout=60,
  )
  if done.returncode:
    raise AssertionError(done.stderr)
  return done.stdout.strip()


@unittest.skipUnless(SERVER, 'PURGE_TEST_PG is not set')
class PurgeActivity(unittest.TestCase):
  def setUp(self):
    server = urlsplit(SERVER)
    self.server = {
      'PGHOST': server.hostname, 'PGPORT': str(server.port or 5432),
      'PGUSER': unquote(server.username or ''), 'PGPASSWORD': unquote(server.password or ''),
      'PGDATABASE': 'postgres',
    }
    name = f'purge_activity_{uuid.uuid4().hex}'
    psql(self.server, f'CREATE DATABASE {name};')
    self.addCleanup(psql, self.server, f'DROP DATABASE {name} WITH (FORCE);')
    self.pg = {**self.server, 'PGDATABASE': name}
    schema = (ROOT / 'infra/init-db.sql').read_text()
    # The role, the database and the switch to it, which are not this test's own.
    schema = re.sub(r'(?m)^(CREATE ROLE|CREATE DATABASE|\\c) .*$', '', schema)
    psql(self.pg, schema)
    psql(self.pg, f"INSERT INTO organizations (id, name) VALUES ('{ORG}', 'Porch Lights');")

  def record(self, who, email, action, subject_id=None, subject=None, detail=None):
    """Stores one entry and returns its id."""
    values = [ORG, who, email, action, subject_id, subject, detail]
    row = ', '.join('NULL' if value is None else f"'{value}'" for value in values)
    return psql(
      self.pg,
      'INSERT INTO organization_activity'
      f' (org_id, user_id, email, action, subject_id, subject, detail) VALUES ({row})'
      ' RETURNING id;',
    )

  def entry(self, entry_id):
    """An entry as `user_id|email|action|subject_id|subject|detail`, with - for NULL."""
    return psql(
      self.pg,
      "SELECT user_id, coalesce(email, '-'), action, coalesce(subject_id, '-'),"
      " coalesce(subject, '-'), coalesce(detail, '-')"
      f" FROM organization_activity WHERE id = '{entry_id}';",
    )

  def remove(self, **options):
    return remove_account(self.pg, GONE, ADDRESS, **options)

  def test_an_entry_stays_without_the_address_of_who_made_it(self):
    entry = self.record(GONE, ADDRESS, 'pigeon_updated', 'p1', 'Porch', 'name')

    self.assertTrue(self.remove())

    self.assertEqual(self.entry(entry), f'{GONE}|-|pigeon_updated|p1|Porch|name')

  def test_an_address_the_person_had_before_goes_too(self):
    entry = self.record(GONE, 'before@example.com', 'pigeon_deleted', 'p1', 'Porch')

    self.assertTrue(self.remove())

    self.assertEqual(self.entry(entry), f'{GONE}|-|pigeon_deleted|p1|Porch|-')

  def test_the_address_goes_from_an_entry_under_another_account_too(self):
    entry = self.record(STAYS, 'Gone@Example.com', 'pigeon_updated', 'p1', 'Porch', 'name')

    self.assertTrue(self.remove())

    self.assertEqual(self.entry(entry), f'{STAYS}|-|pigeon_updated|p1|Porch|name')

  def test_what_others_did_to_the_person_stays_without_their_address(self):
    other = 'stays@example.com'
    role = self.record(STAYS, other, 'member_role', GONE, 'before@example.com', 'member to admin')
    removed = self.record(STAYS, other, 'member_removed', GONE, ADDRESS)

    self.assertTrue(self.remove())

    self.assertEqual(self.entry(role), f'{STAYS}|{other}|member_role|{GONE}|-|member to admin')
    self.assertEqual(self.entry(removed), f'{STAYS}|{other}|member_removed|{GONE}|-|-')

  def test_an_invitation_to_the_person_loses_the_address_however_it_is_spelled(self):
    other = 'stays@example.com'
    invite = '22222222-2222-4222-8222-222222222222'
    made = self.record(STAYS, other, 'invite_created', None, 'Gone@Example.COM', 'member')
    revoked = self.record(STAYS, other, 'invite_revoked', invite, ADDRESS)

    self.assertTrue(self.remove())

    self.assertEqual(self.entry(made), f'{STAYS}|{other}|invite_created|-|-|member')
    self.assertEqual(self.entry(revoked), f'{STAYS}|{other}|invite_revoked|{invite}|-|-')

  def test_an_invitation_typed_with_stray_space_loses_the_address(self):
    other = 'stays@example.com'
    spellings = [f'  {ADDRESS}', f'{ADDRESS} ', f'\t{ADDRESS}\r\n']
    entries = [self.record(STAYS, other, 'invite_created', None, typed) for typed in spellings]

    self.assertTrue(self.remove())

    for entry in entries:
      self.assertEqual(self.entry(entry), f'{STAYS}|{other}|invite_created|-|-|-')

  def test_an_invitation_accepted_at_another_address_loses_it(self):
    entry = self.record(GONE, ADDRESS, 'invite_accepted', None, 'work@example.com', 'member')

    self.assertTrue(self.remove())

    self.assertEqual(self.entry(entry), f'{GONE}|-|invite_accepted|-|-|member')

  def test_the_entries_of_others_do_not_change(self):
    other = 'stays@example.com'
    entries = [
      self.record(STAYS, other, 'pigeon_deleted', 'p2', 'Garden'),
      self.record(STAYS, other, 'invite_created', None, 'not-gone@example.com', 'member'),
      self.record(STAYS, other, 'invite_accepted', None, other, 'member'),
      self.record(STAYS, other, 'member_removed', STAYS, other),
    ]
    before = [self.entry(entry) for entry in entries]
    # Something of the account's, so that the sweep runs.
    self.record(GONE, ADDRESS, 'pigeon_deleted', 'p1', 'Porch')

    self.assertTrue(self.remove())

    self.assertEqual([self.entry(entry) for entry in entries], before)

  def test_an_entry_with_the_address_is_a_row_of_the_account(self):
    other = 'stays@example.com'
    entries = [
      (GONE, 'before@example.com', 'pigeon_deleted', 'p1', 'Porch'),
      (STAYS, ADDRESS, 'pigeon_deleted', 'p1', 'Porch'),
      (STAYS, other, 'member_removed', GONE, 'before@example.com'),
      (STAYS, other, 'invite_created', None, f'{ADDRESS} '),
      (GONE, None, 'invite_accepted', None, 'work@example.com'),
    ]
    for entry in entries:
      with self.subTest(entry):
        psql(self.pg, 'DELETE FROM organization_activity;')
        self.record(*entry)

        self.assertTrue(holds_rows(self.pg, GONE, ADDRESS))

  def test_an_entry_without_the_address_is_not_a_row_of_the_account(self):
    self.record(GONE, None, 'pigeon_deleted', 'p1', 'Porch')
    self.record(STAYS, 'stays@example.com', 'member_removed', GONE)
    self.record(STAYS, 'stays@example.com', 'invite_created', None, 'not-gone@example.com')

    self.assertFalse(holds_rows(self.pg, GONE, ADDRESS))

  def test_a_dry_run_changes_nothing(self):
    entry = self.record(GONE, ADDRESS, 'pigeon_deleted', 'p1', 'Porch')

    self.remove(apply=False)

    self.assertEqual(self.entry(entry), f'{GONE}|{ADDRESS}|pigeon_deleted|p1|Porch|-')

  def test_a_second_run_goes_through_and_changes_nothing(self):
    entry = self.record(GONE, ADDRESS, 'pigeon_deleted', 'p1', 'Porch')
    self.assertTrue(self.remove())
    after = self.entry(entry)

    self.assertTrue(self.remove())

    self.assertEqual(self.entry(entry), after)

  def test_a_database_without_the_table_is_no_obstacle(self):
    psql(self.pg, 'DROP TABLE organization_activity;')

    self.assertFalse(holds_rows(self.pg, GONE, ADDRESS))
    self.assertTrue(self.remove())

  def test_an_address_that_would_not_go_keeps_the_identity(self):
    cases = [('email', GONE, None), ('email', STAYS, None), ('subject', STAYS, GONE)]
    for column, who, subject_id in cases:
      with self.subTest(column=column, who=who):
        psql(self.pg, 'DELETE FROM organization_activity;')
        self.record(who, ADDRESS, 'member_removed', subject_id, ADDRESS)
        # Puts the old value back, as if the sweep had missed it.
        psql(
          self.pg,
          'CREATE OR REPLACE FUNCTION keep_it() RETURNS trigger LANGUAGE plpgsql AS $$'
          f' BEGIN NEW.{column} = OLD.{column}; RETURN NEW; END $$;'
          ' DROP TRIGGER IF EXISTS keep_it ON organization_activity;'
          ' CREATE TRIGGER keep_it BEFORE UPDATE ON organization_activity'
          ' FOR EACH ROW EXECUTE FUNCTION keep_it();',
        )

        self.assertFalse(self.remove())


if __name__ == '__main__':
  unittest.main()
