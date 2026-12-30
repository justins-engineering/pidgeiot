// A flock's own page, as the people who manage the flock see it.
import { randomBytes } from "node:crypto";
import {
  expect,
  expectSoundLayout,
  newOrg,
  newPerson,
  newPigeon,
  signIn,
  sql,
  test,
} from "../support/browser.mjs";

let org;
let owner;
let personal;
let shared;

test.beforeAll(async () => {
  owner = await newPerson("owner");
  org = await newOrg(owner, "Depot Signs");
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

test("a pigeon on another board says it skips its flock's firmware", async ({ page }) => {
  const pigeon = await newPigeon(owner, org, "Sign 1");
  const firmware = { version: "1.0.0", size: 10, sha256: randomBytes(32).toString("hex") };
  await sql(
    `INSERT INTO flock_firmware (org_id, version, size, sha256, board)
     VALUES ($1, $2, $3, $4, 'test_board')`,
    [org, firmware.version, firmware.size, firmware.sha256],
  );
  await signIn(page, owner);
  await page.goto(`/flocks/${pigeon.flock}/pigeons`);
  await page.getByRole("button", { name: "Edit", exact: true }).click();
  const editor = page.getByRole("dialog", { name: "Flock config" });
  await editor.locator("textarea").fill(JSON.stringify({ firmware, interval: 60 }));
  await editor.getByRole("button", { name: "Save and send" }).click();
  await expect(
    page.getByText("The firmware skips 1 of them, tagged for another board or none."),
  ).toBeVisible();
  await expectSoundLayout(page);

  await expect(async () => {
    await page.goto(`/flocks/${pigeon.flock}/pigeons/${pigeon.id}`);
    await expect(
      page.getByText("This pigeon skips its flock's firmware, which is built for another board."),
    ).toBeVisible();
  }).toPass({ timeout: 25_000 });
  await expectSoundLayout(page);
});
