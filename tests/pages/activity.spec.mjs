// The activity record on an organization's page.
import {
  expect,
  expectSoundLayout,
  newOrg,
  newPerson,
  newPigeon,
  setRole,
  signIn,
  sql,
  test,
} from "../support/browser.mjs";

let org;
let owner;
let admin;

test.beforeAll(async () => {
  owner = await newPerson("owner");
  admin = await newPerson("admin");
  org = await newOrg(owner, "Depot Signs");
  await setRole(org, admin, "admin");
});

const record = (page) => page.locator("#org-activity");

test("an admin reads who did what, and whether it went through", async ({ page }) => {
  const pigeon = await newPigeon(owner, org, "Sign 1");
  await owner.call("PUT", `/pigeons/${pigeon.id}/shadow`, { target_config: { interval: 60 } });
  await sql(
    `INSERT INTO organization_activity (org_id, user_id, email, action, subject, went_through)
     VALUES ($1, $2, $3, 'pigeon_deleted', 'Sign 2', false)`,
    [org, owner.id, owner.email],
  );
  await signIn(page, admin);
  await page.goto(`/orgs/${org}`);

  const entries = record(page).getByRole("listitem");
  const changed = entries.filter({ hasText: "Changed a pigeon's config" });
  await expect(changed).toContainText("Sign 1");
  await expect(changed).toContainText("interval");
  await expect(changed).toContainText(owner.email);
  await expect(changed).not.toContainText("Refused");
  const refused = entries.filter({ hasText: "Sign 2" });
  await expect(refused).toContainText("Deleted a pigeon");
  await expect(refused.getByText("Refused", { exact: true })).toBeVisible();
  await expectSoundLayout(page);
});

test("older entries follow on request", async ({ page }) => {
  const busy = await newOrg(owner, "Busy Signs");
  await sql(
    `INSERT INTO organization_activity (org_id, user_id, email, action, subject, went_through, at)
     SELECT $1::uuid, $2::uuid, $3, 'pigeon_updated', 'Sign ' || n, true, now() - n * interval '1 hour'
     FROM generate_series(1, 60) AS n`,
    [busy, owner.id, owner.email],
  );
  await signIn(page, owner);
  await page.goto(`/orgs/${busy}`);
  await expect(record(page).getByRole("listitem")).toHaveCount(50);
  await record(page).getByRole("button", { name: "Show older" }).click();
  await expect(record(page).getByRole("listitem")).toHaveCount(60);
  await expect(record(page).getByRole("listitem").last()).toContainText("Sign 60");
  await expect(record(page).getByRole("button", { name: "Show older" })).toHaveCount(0);
  await expectSoundLayout(page);
});

test("a member sees no activity record", async ({ page }) => {
  const member = await newPerson("member");
  await setRole(org, member, "member");
  await signIn(page, member);
  await page.goto(`/orgs/${org}`);
  await expect(page.getByRole("heading", { name: /^Members/ })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Activity", exact: true })).toHaveCount(0);
});
