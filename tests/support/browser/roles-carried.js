import { execFile } from 'node:child_process';
import { showOnly } from './access-card.js';
import { expectGoodLayout } from './layout.js';
import { waitUntilStill } from './org-visits.js';

// No route grants a plan or sets the messages of a month, so both are written to the database.

/** Grants an organization a plan by hand, with the statement of docs/infra/org-comps.md. */
export async function grantPlan(organization, plan) {
  await changeOneRow('the grant of a plan', `
    UPDATE organizations
    SET comp_plan = :'plan',
        comp_note = 'A plan for a page test',
        comp_granted_at = now(),
        updated_at = now()
    WHERE id = :'organization'::uuid
    RETURNING 1;`, { organization, plan });
}

/**
 * Sets the messages an organization has used this month. Without a subscription its period is the
 * calendar month, and there is no row before a device of it reports.
 */
export async function spendMonth(organization, messages) {
  await changeOneRow("the month's messages", `
    INSERT INTO billing_usage_periods
      (owner_kind, owner_id, period_start, period_end, billable_messages)
    SELECT 'org', :'organization'::uuid, month AT TIME ZONE 'UTC',
      (month + interval '1 month') AT TIME ZONE 'UTC', :'messages'::bigint
    FROM date_trunc('month', now() AT TIME ZONE 'UTC') AS month
    ON CONFLICT (owner_kind, owner_id, period_start)
      DO UPDATE SET billable_messages = EXCLUDED.billable_messages
    RETURNING 1;`, { organization, messages });
}

/** The layout check of one part of the page. A reload brings the rest back. */
export async function keepsTheLayoutRules(part) {
  const page = part.page();
  await showOnly(part);
  // Hiding the rest starts transitions.
  await waitUntilStill(page);
  await expectGoodLayout(page);
}

/** Runs a statement that returns a line for each row it changed, and fails unless that is one. */
async function changeOneRow(what, statement, values) {
  // psql fills in a variable only in a statement it reads from its input.
  const variables = Object.entries(values).flatMap(([name, value]) => ['-v', `${name}=${value}`]);
  const env = { PATH: process.env.PATH, ...databaseParts() };
  const changed = await new Promise((resolve, reject) => {
    const psql = execFile('psql', ['-X', '-q', '-A', '-t', '-v', 'ON_ERROR_STOP=1', ...variables],
      { env, timeout: 10_000 }, (error, output) => {
        // psql's own message can name the account, so it stays out of the report.
        if (error) reject(new Error(`psql did not write ${what} (exit code ${error.code})`));
        else resolve(output.split('\n').filter(Boolean).length);
      });
    // A psql that ended early has its say through the exit code.
    psql.stdin.on('error', () => {});
    psql.stdin.end(statement);
  });
  if (changed !== 1) throw new Error(`${what} changed ${changed} rows and not one`);
}

/** The database's address in the variables psql reads, since a command line is seen by everyone. */
function databaseParts() {
  const address = process.env.TEST_DATABASE_URL;
  // The error of new URL() holds the address, and so the password.
  if (!URL.canParse(address)) {
    throw new Error('TEST_DATABASE_URL is no address. Run the tests through scripts/test.');
  }
  const url = new URL(address);
  if (!['127.0.0.1', 'localhost'].includes(url.hostname)) {
    throw new Error('TEST_DATABASE_URL is not on this machine');
  }
  return {
    PGHOST: url.hostname,
    PGPORT: url.port,
    PGUSER: decodeURIComponent(url.username),
    PGPASSWORD: decodeURIComponent(url.password),
    PGDATABASE: url.pathname.slice(1),
    PGSSLMODE: url.searchParams.get('sslmode') ?? 'prefer',
  };
}
