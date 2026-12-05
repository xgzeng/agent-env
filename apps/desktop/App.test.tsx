import { expect, open, test } from "nsh/test";

test("opens the project workspace", async () => {
  const app = await open(".");
  expect(app.texts()).toContain("Recent Projects");
  expect(app.texts()).toContain("Open a project to view its Library.");
});
