import { expect, open, test } from "nsh/test";

test("opens the project workspace", async () => {
  const app = await open(".");
  expect(app.texts()).toContain("PROJECTS");
  expect(app.texts()).toContain("Open a project to view its Library.");

  await app.press("label:Hide sidebar");
  expect(app.texts()).not.toContain("PROJECTS");
  await app.press("label:Show sidebar");
  expect(app.texts()).toContain("PROJECTS");
});

test("closing the workspace quits the app", async () => {
  const app = await open(".", { platform: "macos" });
  await app.window("main").pressClose();
  expect(app.quit()).toBe(true);
});

test("switches theme and appearance at runtime", async () => {
  const app = await open(".");
  await app.waitFor("Default");
  await app.press("label:Theme and appearance");
  await app.press("Nord");
  await app.waitFor("Nord");

  await app.press("label:Theme and appearance");
  await app.press("Dark");
  await app.waitFor("Dark");
});
