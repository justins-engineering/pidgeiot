// A flock's own page, as the people who manage the flock see it.
import {
  expect,
  expectSoundLayout,
  newOrg,
  newPerson,
  signIn,
  test,
} from "../support/browser.mjs";

let owner;
let personal;
let shared;

test.beforeAll(async () => {
  owner = await newPerson("owner");
  const org = await newOrg(owner, "Depot Signs");
  personal = (await owner.call("POST", "/flocks", { name: "Bench" })).id;
  shared = (await owner.call("POST", "/flocks", { name: "Platforms" })).id;
  await owner.call("POST", `/flocks/${shared}/transfer`, { org_id: org });
});

test("deleting an organization's flock keeps its firmware images", async ({ page }) => {
  await signIn(page, owner);
  await page.goto(`/flocks/${shared}/pigeons`);
  await expect(
    page.getByText("Firmware images stay in your organization's catalog."),
  ).toBeVisible();
  await page.getByRole("button", { name: "Delete Flock" }).click();
  await expect(page.getByText("with its alert definitions.")).toBeVisible();
  await expectSoundLayout(page);
});

test("deleting a personal flock deletes its firmware images", async ({ page }) => {
  await signIn(page, owner);
  await page.goto(`/flocks/${personal}/pigeons`);
  await page.getByRole("button", { name: "Delete Flock" }).click();
  await expect(page.getByText("with its firmware catalog and alert definitions.")).toBeVisible();
  await expectSoundLayout(page);
});
