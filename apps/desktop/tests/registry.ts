import { expect, open } from "nsh/test";

export async function checkRegistry(repo: string) {
  const app = await open(".", {
    platform: "macos", width: 960, height: 560,
    storage: { recent_projects: JSON.stringify([repo]) },
  });

  const replace = async (field: string, value: string) => {
    await app.type(field, "");
    await app.keyboard.press("Meta+A");
    await app.type(field, value);
    await app.keyboard.press("Enter");
  };
  await app.press("label:Add preset");
  await app.waitFor("text:Preset details");
  await app.press("text:MCP Library");
  await app.press("text:Add server");
  await app.waitFor("text:Edit server");
  await replace("label:Name", "Local search");
  await replace("label:Command", "search-fixture");
  await app.press("text:Add argument");
  await app.type("label:Argument 1", "two words");
  await app.keyboard.press("Enter");
  await app.waitFor("text:Edit server");
  await app.press("text:Back to MCP Library");
  await app.waitFor("text:Local search");

  await app.press("text:Add server");
  await app.waitFor("text:Edit server");
  await replace("label:Name", "Documentation API");
  await app.press("text:Streamable HTTP");
  await app.type("label:Endpoint", "https://example.invalid/mcp");
  await app.keyboard.press("Enter");
  await app.waitFor("text:Edit server");
  await app.press("text:Back to MCP Library");
  await app.waitFor("text:Documentation API");

  await app.press("text:New preset");
  await app.type("label:Description", "Fixture preset");
  await app.keyboard.press("Enter");
  await app.press("label:Enable Local search");
  expect(app.accessibility("label:Enable Local search")?.checked).toBe("true");
  await app.press("label:Enable Documentation API");
  expect(app.texts()).not.toContain("Save");
  expect(app.texts()).not.toContain("Cancel");
  expect(app.accessibility("label:Enable Documentation API")?.checked).toBe("true");
  await app.press("label:Add preset");
  await app.waitFor("text:New preset 2");
  await app.press("label:Delete preset New preset 2");
  await app.press("text:Delete");
  expect(app.texts()).not.toContain("New preset 2");

  await app.press("id:recent-" + repo);
  await app.waitFor("id:library-search");
  await app.type("id:library-search", "search");
  await app.press("text:MCP Library");
  expect(app.accessibility("id:recent-" + repo)?.selected).toBe(false);
  await app.press("id:recent-" + repo);
  await app.waitFor("id:library-search");
  expect(app.texts()).toContain("Documentation API");
}
