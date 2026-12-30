// The labels that name a role or an organization.
import {
  expect,
  expectSoundLayout,
  newOrg,
  newPerson,
  newPigeon,
  setRole,
  signIn,
  test,
} from "../support/browser.mjs";

let org;
let pigeon;
const people = {};

test.beforeAll(async () => {
  for (const role of ["owner", "viewer"]) people[role] = await newPerson(role);
  org = await newOrg(people.owner, "Harbor Signs");
  await setRole(org, people.viewer, "viewer");
  pigeon = await newPigeon(people.owner, org, "Platform 5");
});

/** Checks that every "view-only" on the page is on one line inside its label. */
async function expectWholeLabels(page) {
  const labels = page.locator(".badge").filter({ hasText: /^view-only$/ });
  await expect(labels.first()).toBeVisible();
  for (const label of await labels.all()) {
    const lines = await label.evaluate((element) => {
      const range = document.createRange();
      range.selectNodeContents(element);
      return new Set([...range.getClientRects()].map((line) => Math.round(line.top))).size;
    });
    expect(lines, "lines in the label").toBe(1);
  }
  await expectSoundLayout(page);
}

test("the view-only label is whole on the pages of an organization", async ({ page }) => {
  await signIn(page, people.viewer);
  await page.goto(`/orgs/${org}`);
  await expectWholeLabels(page);
  await page.goto("/orgs");
  await expectWholeLabels(page);
});

test("the view-only label is whole in the list of people", async ({ page }) => {
  await people.owner.call("POST", `/orgs/${org}/invites`, {
    email: "guest@example.com",
    role: "viewer",
  });
  await signIn(page, people.owner);
  await page.goto(`/orgs/${org}`);
  await expect(page.getByText("guest@example.com")).toBeVisible();
  await expectWholeLabels(page);
});

test("the access card names the organization and not the reader", async ({ page }) => {
  await signIn(page, people.viewer);
  await page.goto(`/flocks/${pigeon.flock}/pigeons/${pigeon.id}`);
  const card = page.locator("#aclInfo");
  await expect(card).toContainText("Your organization");
  await expect(card.locator(".badge").filter({ hasText: /^You$/ })).toHaveCount(0);
  await expectSoundLayout(page);
});
