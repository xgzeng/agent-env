import { expect, open } from "nsh/test";

export async function members() {
  const app = await open(".", { platform: "macos", width: 960, height: 700 });
  await app.press("id:sidebar-preset/large");
  const search = "id:member-search";
  await app.waitFor(search);
  await app.paste(search, { text: "ENTRY-199" });
  await app.waitFor("id:preset-skill/entry-199");
  expect(app.texts()).toContain("2 of 205 included");
  await app.keyboard.press("Tab");
  await app.keyboard.press("Space");
  await app.waitFor("text:No matching skills.");
  await app.paste(search, { text: "" });
  await app.keyboard.press("Meta+A");
  await app.keyboard.press("Backspace");
  await app.waitFor("id:preset-skill/lookup");
  await app.waitFor("id:preset-mcp/lookup");
  await app.paste(search, { text: "gone" });
  await app.press("id:preset-skill/gone");
  await app.waitFor("text:No matching skills.");
  await app.press("id:preset-mcp/gone");
  await app.waitFor("text:No matching servers.");
  expect(app.texts()).toContain("1 of 204 included");
  expect(app.texts()).toContain("1 of 3 included");
}

export async function offline() {
  const app = await open(".", { platform: "macos" });
  await app.press("id:sidebar-preset/large");
  await app.waitFor("text:Skills Manager catalog is unavailable.");
  expect(app.accessibility("id:preset-skill/lookup")?.checked).toBe("true");
  expect(app.accessibility("id:preset-mcp/lookup")?.checked).toBe("true");
}
