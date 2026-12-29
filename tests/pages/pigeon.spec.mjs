// The page of one pigeon, as each role in the organization that holds it sees it.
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

let pigeon;
const people = {};

test.beforeAll(async () => {
  for (const role of ["owner", "admin", "member", "viewer"]) {
    people[role] = await newPerson(role);
  }
  const org = await newOrg(people.owner, "Depot Signs");
  for (const role of ["admin", "member", "viewer"]) await setRole(org, people[role], role);
  pigeon = await newPigeon(people.owner, org, "Platform 2");
  await people.owner.call("POST", `/pigeons/${pigeon.id}/alerts`, {
    name: "Too warm",
    condition: { Threshold: { key: "temp", comparator: "Gt", value: 30 } },
    channel: { Email: { to: [people.owner.email] } },
  });
});

async function open(page, role) {
  await signIn(page, people[role]);
  await page.goto(`/flocks/${pigeon.flock}/pigeons/${pigeon.id}`);
  await expect(page.getByRole("heading", { name: "Platform 2" })).toBeVisible();
  await expect(page.getByText("Too warm")).toBeVisible();
}

const forManagers = [
  ["#connectorInfo", "Refresh Token"],
  ["#telemetryEndpointInfo", "Configure"],
  ["#pigeon-danger-zone", "Delete Pigeon"],
];
const forMembers = [
  ["#pigeonInfo", "Edit"],
  ["#pigeon-suspension", "Suspend"],
  ["#shadowInfo", "Edit"],
  ["#pigeonAlerts", "Add Alert"],
];

async function expectControls(page, controls, count) {
  for (const [part, name] of controls) {
    const control = page.locator(part).getByRole("button", { name, exact: true });
    await expect(control, `${name} in ${part}`).toHaveCount(count);
  }
}

test("an admin has every control", async ({ page }) => {
  await open(page, "admin");
  await expect(page.getByRole("button", { name: "Upload Firmware" })).toBeVisible();
  await expectControls(page, forManagers, 1);
  await expectControls(page, forMembers, 1);
  await expectSoundLayout(page);
});

test("a member changes settings and alerts, and nothing an admin keeps", async ({ page }) => {
  await open(page, "member");
  await expect(page.getByRole("button", { name: "Upload Firmware" })).toHaveCount(0);
  await expectControls(page, forManagers, 0);
  await expectControls(page, forMembers, 1);
  await page.locator("#pigeonInfo").getByRole("button", { name: "Edit" }).click();
  await expect(page.getByPlaceholder("e.g., Sensor Node Alpha")).toBeVisible();
  await expect(page.getByPlaceholder("e.g., circuitdojo_feather/nrf9160/ns")).toBeDisabled();
  await expectSoundLayout(page);
});

test("a view-only person sees the pigeon and no control", async ({ page }) => {
  await open(page, "viewer");
  await expect(page.getByRole("button", { name: "Upload Firmware" })).toHaveCount(0);
  await expectControls(page, forManagers, 0);
  await expectControls(page, forMembers, 0);
  const alert = page.getByRole("row").filter({ hasText: "Too warm" });
  await expect(alert.getByRole("button")).toHaveCount(0);
  await expect(alert.getByRole("checkbox")).toBeDisabled();
  await expect(alert.getByText("notifies")).toHaveCount(0);
  await expect(page.locator("#logViewer").getByText(/Upload this firmware build/)).toHaveCount(0);
  await expectSoundLayout(page);
});
