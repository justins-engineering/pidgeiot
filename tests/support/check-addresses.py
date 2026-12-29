#!/usr/bin/env python3
"""Refuses the test environment's settings when an outside address in them is not a local one.

Usage: check-addresses.py <dovecote/wrangler.toml> <dovecote/.dev.vars.test>
                          <fancier/wrangler.toml> <fancier/.env.test>

Also reads the database address from its environment. Lists every fault by the name of its key and
never prints a value, since some are secrets. Exits 0 when all is well and 1 otherwise.
"""

import os
import re
import sys
import tomllib
from urllib.parse import urlsplit

LOCAL_HOSTS = ("localhost", "127.0.0.1", "::1")
DATABASE = "CLOUDFLARE_HYPERDRIVE_LOCAL_CONNECTION_STRING_YugabyteDB"

# The backend falls back to a real host when one of these is missing, so missing is a fault too.
LOCAL = ("STRIPE_API_BASE", "ROOT_URL", "DEVICE_API_HOST", "KRATOS_BROWSER_URL")
LOCAL_OR_EMPTY = ("GREPTIMEDB_ENDPOINT", "COAP_DEVICE_HOST", "MQTT_DEVICE_HOST")
# These switch on calls to addresses that are constants in the backend.
EMPTY = ("THINGSPACE_CALLBACK_ALLOWED_IPS", "NIDD_ALLOWED_ORG_IDS")
ABSENT = (
  "RULES_ACCOUNT_ID",
  "RULES_NAMESPACE",
  "RULES_DISPATCH",
  "ACCESS_LOG_ACCOUNT_ID",
  "OPS_ALERT_EMAIL",
  "CF_ACCESS_CERTS_URL",
  "CF_ACCESS_AUD",
)
SECRETS = (
  "KRATOS_HOOK_SECRET",
  "STRIPE_WEBHOOK_SECRET",
  "STRIPE_SECRET_KEY",
  "COAP_SERVICE_SECRET",
)
SECRET_PREFIX = "test-stack-"

# A dotted name or address, a name with a port, or an IPv6 address. One word alone could be
# anything, so it does not count.
BARE_HOST = re.compile(
  r"(//)?(\S+@)?"
  r"(\[[\da-fA-F:.]+\](:\d*)?|[\w-]+(\.[\w-]+)+\.?(:\d*)?|[\w-]+:\d+)([/?#].*)?"
  r"|[\da-fA-F]*:[\da-fA-F.]*:[\da-fA-F:.]*"
)

faults = []


def is_local(address):
  """Whether the host parsed out of a URL, or out of a bare host and port, is a local one."""
  # Parsers disagree on the host when one of these is in the address.
  if not isinstance(address, str) or re.search(r"[\s\\]", address):
    return False
  if address == "::1":
    return True
  try:
    return urlsplit(address if "://" in address else "//" + address).hostname in LOCAL_HOSTS
  except ValueError:
    return False


def read_toml(path):
  try:
    with open(path, "rb") as file:
      return tomllib.load(file)
  except (OSError, ValueError) as error:
    faults.append(f"{path}: cannot be read ({type(error).__name__})")
    return {}


def read_names(path):
  """The NAME=value lines of an env file. Anything fancier than that is a fault."""
  try:
    with open(path, encoding="utf-8") as file:
      lines = file.read().splitlines()
  except (OSError, ValueError) as error:
    faults.append(f"{path}: cannot be read ({type(error).__name__})")
    return {}
  names = {}
  for number, line in enumerate(lines, 1):
    if not line.strip() or line.startswith("#"):
      continue
    match = re.fullmatch(r"""(\w+)=("?)([^"'#\s]*)\2""", line)
    if not match or match[1] in names:
      faults.append(f"{path}: line {number} is not one new NAME=value")
      continue
    names[match[1]] = match[3]
  return names


def check_present(where, names, keys):
  for key in keys:
    if not names.get(key):
      faults.append(f"{where}: {key} is missing or empty")
    elif not is_local(names[key]):
      faults.append(f"{where}: {key} is not a local address")


def check_routes(where, block):
  routes = list(block.get("routes", []))
  if "route" in block:
    routes.append(block["route"])
  if not routes:
    faults.append(f"{where}: has no route, so it would take production's")
  for route in routes:
    if not is_local(route.get("pattern") if isinstance(route, dict) else route):
      faults.append(f"{where}: a route is not a local address")


def check_unlisted(where, names, listed):
  """Guards an address that nobody has added to the lists above yet."""
  for key, value in names.items():
    if key in listed:
      continue
    # A value can hold several, in a list or with commas between.
    parts = re.split(r"[\s,'\"]+", str(value))
    hosts = [part for part in parts if BARE_HOST.fullmatch(part)]
    if ("://" in str(value) and not is_local(value)) or not all(map(is_local, hosts)):
      faults.append(f"{where}: {key} is not a local address")


def check_bindings(where, block):
  if "dispatch_namespaces" in block:
    faults.append(f"{where}: dispatch_namespaces must not be there, it has no local stand-in")
  tables = [block]
  while tables:
    table = tables.pop()
    for key, value in table.items():
      if key == "remote" and value is not False:
        faults.append(f"{where}: a binding is remote")
      if key == "localConnectionString" and not is_local(value):
        faults.append(f"{where}: localConnectionString is not a local address")
      for item in value if isinstance(value, list) else [value]:
        if isinstance(item, dict):
          tables.append(item)


def check_backend(path):
  where = f"{path} [env.test]"
  block = read_toml(path).get("env", {}).get("test", {})
  names = block.get("vars", {})
  check_present(where, names, LOCAL)
  for key in LOCAL_OR_EMPTY:
    if names.get(key) and not is_local(names[key]):
      faults.append(f"{where}: {key} is not a local address")
  for key in EMPTY:
    if names.get(key) != "":
      faults.append(f"{where}: {key} must be there and empty")
  for key in ABSENT:
    if key in names:
      faults.append(f"{where}: {key} must not be there")
  check_unlisted(where, names, LOCAL + LOCAL_OR_EMPTY + EMPTY + ABSENT)
  check_bindings(where, block)
  check_routes(where, block)


def check_secrets(path):
  names = read_names(path)
  for key in SECRETS:
    if key not in names:
      faults.append(f"{path}: {key} is missing")
  for key, value in names.items():
    if key not in SECRETS:
      faults.append(f"{path}: {key} must not be there")
    elif not value.startswith(SECRET_PREFIX):
      faults.append(f"{path}: {key} was not made by scripts/test")


def check_dashboard(config, env_file):
  where = f"{config} [env.test]"
  block = read_toml(config).get("env", {}).get("test", {})
  check_unlisted(where, block.get("vars", {}), ())
  check_bindings(where, block)
  check_routes(where, block)

  names = read_names(env_file)
  check_present(env_file, names, ("API_HOST", "KRATOS_BROWSER_URL"))
  check_unlisted(env_file, names, ("API_HOST", "KRATOS_BROWSER_URL"))


def main():
  if len(sys.argv) != 5:
    print(__doc__, file=sys.stderr)
    return 1
  backend, secrets, dashboard, env_file = sys.argv[1:]
  check_backend(backend)
  check_secrets(secrets)
  check_dashboard(dashboard, env_file)
  check_present("the environment", os.environ, (DATABASE,))
  for fault in faults:
    print(f"address check: {fault}", file=sys.stderr)
  return 1 if faults else 0


if __name__ == "__main__":
  sys.exit(main())
