// The page of one organization, as each role sees it.
import {
  expect,
  expectSoundLayout,
  newOrg,
  newPerson,
  setRole,
  signIn,
  sql,
  test,
} from "../support/browser.mjs";

let org;
const people = {};

test.beforeAll(async () => {
  for (const role of ["owner", "admin", "member", "viewer"]) {
    people[role] = await newPerson(role);
  }
  org = await newOrg(people.owner, "Depot Signs");
  for (const role of ["admin", "member", "viewer"]) await setRole(org, people[role], role);
});

async function open(page, role) {
  await signIn(page, people[role]);
  await page.goto(`/orgs/${org}`);
  await expect(page.getByRole("heading", { name: "Depot Signs" })).toBeVisible();
}

const section = (page, name) => page.getByRole("heading", { name, exact: true });

test("an owner sees the plan, pays for it, and keeps the business details", async ({ page }) => {
  await open(page, "owner");
  await expect(page.getByText("Complimentary (growth)")).toBeVisible();
  await expect(page.getByRole("button", { name: "Upgrade to scale" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Save details" })).toBeVisible();
  await expectSoundLayout(page);
});

test("an admin sees the plan and usage, and no way to pay", async ({ page }) => {
  await open(page, "admin");
  await expect(page.getByText("Complimentary (growth)")).toBeVisible();
  await expect(page.getByRole("button", { name: /Upgrade to/ })).toHaveCount(0);
  await expect(section(page, "Business details")).toHaveCount(0);
  await expectSoundLayout(page);
});

test("an admin makes a member view-only, and has no control over the owner", async ({ page }) => {
  const other = await newPerson("other");
  await setRole(org, other, "member");
  await open(page, "admin");
  const row = (person) => page.getByRole("row").filter({ hasText: person.email });
  await expect(row(people.owner).getByRole("combobox")).toHaveCount(0);
  await expect(row(people.owner).getByRole("button", { name: "Remove" })).toHaveCount(0);

  const role = row(other).getByRole("combobox");
  await expect(role.getByRole("option")).toHaveText(["admin", "member", "view-only"]);
  await role.selectOption("view-only");
  await expect
    .poll(() => sql("SELECT role FROM organization_members WHERE user_id = $1", [other.id]))
    .toEqual([{ role: "viewer" }]);
  await expectSoundLayout(page);
});

test("an admin invites someone view-only", async ({ page }) => {
  await open(page, "admin");
  await page.getByPlaceholder("teammate@example.com").fill("guest@example.com");
  const role = page.locator("#org-invite").getByRole("combobox");
  await expect(role.getByRole("option", { name: "view-only" })).toHaveCount(1);
  await role.selectOption("view-only");
  await page.getByRole("button", { name: "Send invite" }).click();
  await expect(page.getByText("joins as view-only")).toBeVisible();
  await expectSoundLayout(page);
});

test("a member sees the people, and nothing of the plan", async ({ page }) => {
  await open(page, "member");
  await expect(page.getByText(people.owner.email)).toBeVisible();
  await expect(section(page, "Billing")).toHaveCount(0);
  await expect(section(page, "Business details")).toHaveCount(0);
  await expectSoundLayout(page);
});

test("a view-only person sees no people and no plan", async ({ page }) => {
  await open(page, "viewer");
  await expect(page.locator("header").getByText("view-only", { exact: true })).toBeVisible();
  await expect(section(page, "Flocks (0)")).toBeVisible();
  await expect(page.getByRole("heading", { name: /^Members/ })).toHaveCount(0);
  await expect(section(page, "Billing")).toHaveCount(0);
  await expect(section(page, "Business details")).toHaveCount(0);
  await expectSoundLayout(page);
});

test("a member is told when the organization is paused", async ({ page }) => {
  const owner = await newPerson("owner");
  const member = await newPerson("member");
  const paused = await newOrg(owner, "Paused Signs");
  await setRole(paused, member, "member");
  await sql(
    `INSERT INTO billing_usage_periods
       (owner_kind, owner_id, period_start, period_end, billable_messages)
     VALUES ('org', $1, date_trunc('month', now()),
       date_trunc('month', now()) + interval '1 month', 1000000000)`,
    [paused],
  );
  await signIn(page, member);
  await page.goto(`/orgs/${paused}`);
  await expect(page.getByRole("status").getByText("This organization is paused")).toBeVisible();
  await expectSoundLayout(page);
});
