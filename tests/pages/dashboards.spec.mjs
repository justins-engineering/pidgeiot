// An organization's shared dashboards, as a member and a view-only person see them.
import {
  expect,
  expectSoundLayout,
  newOrg,
  newPerson,
  setRole,
  signIn,
  test,
} from "../support/browser.mjs";

let dashboard;
const people = {};

test.beforeAll(async () => {
  for (const role of ["owner", "member", "viewer"]) people[role] = await newPerson(role);
  const org = await newOrg(people.owner, "Depot Signs");
  for (const role of ["member", "viewer"]) await setRole(org, people[role], role);
  const made = await people.owner.call("POST", "/dashboards", { name: "Platforms", org_id: org });
  dashboard = made.id;
});

const shared = { name: "Depot Signs (shared with its members)" };

test("a member makes and edits a shared dashboard", async ({ page }) => {
  await signIn(page, people.member);
  await page.goto("/dashboards");
  await expect(page.getByRole("heading", { name: "Platforms" })).toBeVisible();
  await page.getByRole("button", { name: "New dashboard" }).click();
  await expect(page.getByRole("option", shared)).toHaveCount(1);
  await expectSoundLayout(page);

  await page.goto(`/dashboards/${dashboard}`);
  await expect(page.getByRole("heading", { name: "Platforms" })).toBeVisible();
  await page.getByRole("button", { name: "Edit", exact: true }).click();
  await expect(page.getByRole("button", { name: "Add widget" })).toBeVisible();
  await expectSoundLayout(page);
});

test("a view-only person reads a shared dashboard and can copy it", async ({ page }) => {
  await signIn(page, people.viewer);
  await page.goto("/dashboards");
  await expect(page.getByRole("heading", { name: "Platforms" })).toBeVisible();
  await page.getByRole("button", { name: "New dashboard" }).click();
  await expect(page.getByRole("option", { name: "Me (personal)" })).toHaveCount(1);
  await expect(page.getByRole("option", shared)).toHaveCount(0);

  await page.goto(`/dashboards/${dashboard}`);
  await expect(page.getByText("Copy it to make your own changes")).toBeVisible();
  await expect(page.getByRole("button", { name: "Edit", exact: true })).toHaveCount(0);
  await expectSoundLayout(page);
});
