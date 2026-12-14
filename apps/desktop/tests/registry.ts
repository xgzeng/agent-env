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
  await app.waitFor("text:MCP Servers");
  await app.press("label:MCP Library");
  await app.press("text:Add stdio server");
  await app.waitFor("label:Command and arguments");
  await replace("label:Name", "Local search");
  await replace("label:Command and arguments", "search-fixture 'two words'");
  await app.type("label:Child variable 1", "TARGET_TOKEN");
  await app.type("label:Source variable 1", "SOURCE_TOKEN");
  expect(app.accessibility("label:Child variable 2")).toBe(null);
  await app.press("label:Add mapping");
  await app.waitFor("label:Child variable 2");
  await app.press("text:Save");
  await app.waitFor("text:Local search");

  await app.press("text:Add HTTP server");
  await app.waitFor("label:Endpoint");
  await replace("label:Name", "Documentation API");
  await replace("label:Endpoint", "https://example.invalid/mcp");
  expect(app.accessibility("label:Command and arguments")).toBe(null);
  await app.type("label:Header 1", "X-Client");
  await app.type("label:Source variable 1", "CLIENT_TOKEN");
  expect(app.accessibility("label:Header 2")).toBe(null);
  await app.press("label:Add mapping");
  await app.waitFor("label:Header 2");
  await app.press("text:Save");
  await app.waitFor("text:Documentation API");

  await app.press("text:Add stdio server");
  await app.waitFor("label:Command and arguments");
  expect(app.texts()).not.toContain("Delete server");
  await replace("label:Name", "Discarded name");
  await app.press("text:Cancel");
  await app.waitFor("text:Unsaved changes");
  await app.press("text:Discard");
  expect(app.texts()).not.toContain("Discarded name");
  await app.press("label:Actions for new-server");
  await app.press("role:menuitem[Delete]");
  await app.press("text:Delete");
  expect(app.texts()).not.toContain("new-server");

  await app.press("text:New preset");
  await app.type("label:Description", "Fixture preset");
  await app.keyboard.press("Enter");
  await app.press("label:Enable skill keep");
  expect(app.accessibility("label:Enable skill keep")?.checked).toBe("true");
  await app.press("label:Enable Local search");
  expect(app.accessibility("label:Enable Local search")?.checked).toBe("true");
  await app.press("label:Enable Documentation API");
  expect(app.texts()).not.toContain("Save");
  expect(app.texts()).not.toContain("Cancel");
  expect(app.accessibility("label:Enable Documentation API")?.checked).toBe("true");
  await app.press("id:sidebar-presets");
  await app.waitFor("id:presets-search");
  expect(app.texts()).toContain("Fixture preset");
  await app.type("id:presets-search", "Documentation");
  expect(app.texts()).toContain("New preset");
  await app.keyboard.press("Meta+A");
  await app.keyboard.press("Backspace");
  await app.press("label:Open preset New preset");
  await app.waitFor("text:MCP Servers");
  await app.press("label:Back to Presets");
  await app.waitFor("id:presets-search");
  await app.press("label:Add preset");
  await app.waitFor("text:New preset 2");
  await app.press("label:Delete preset New preset 2");
  await app.press("text:Delete");
  expect(app.texts()).not.toContain("New preset 2");

  await app.press("id:recent-" + repo);
  await app.waitFor("id:library-search");
  await app.type("id:library-search", "search");
  await app.press("label:MCP Library");
  expect(app.accessibility("id:recent-" + repo)?.selected).toBe(false);
  await app.press("id:recent-" + repo);
  await app.waitFor("id:library-search");
  expect(app.texts()).toContain("Documentation API");
}
