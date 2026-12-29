#!/usr/bin/env python3
"""Print the checks CI runs, one command a line, so the same lines can be run in a local clone.

Usage: .github/ci-commands.py [job]

A check is a run step that starts with `scripts/` or `cargo `. Every other step is named on stderr,
so a check that this rule misses is seen.
"""
import sys
from pathlib import Path

import yaml

CHECKS = ('scripts/', 'cargo ')

jobs = yaml.safe_load((Path(__file__).parent / 'workflows/test.yml').read_text())['jobs']
wanted = sys.argv[1:] or list(jobs)

for job in wanted:
  if job not in jobs:
    sys.exit(f'No job named {job}. Jobs: {", ".join(jobs)}')

  for step in jobs[job]['steps']:
    run = step.get('run', '').strip()
    if run.startswith(CHECKS):
      print(run, flush=True)
    else:
      print(f'left out: {job}: {step["name"]}', file=sys.stderr)
