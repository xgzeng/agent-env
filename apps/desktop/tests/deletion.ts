import { expect, open } from "nsh/test";

export async function checkDeletion(repo: string) {
  const app = await open(".", {
    platform: "macos", width: 1120, height: 940,
    storage: { recent_projects: JSON.stringify([repo]) },
  });
  const preset = (id: string) => "id:sidebar-preset/" + id;
  const deleteItem = "role:menuitem[Delete]";
  const heading = (name: string) => app.layout("text:" + name)!.x;
  expect(heading("PRESETS")).toBe(heading("LIBRARY"));
  expect(heading("PROJECTS")).toBe(heading("LIBRARY"));
  expect(app.layout("label:Add preset")!.x).toBe(app.layout("label:Open Project…")!.x);
  await app.press(preset("kit"));
  // Reach the second preset's menu without changing the selected preset.
  for (let i = 0; i < 9; i++) await app.keyboard.press("Tab");
  await app.keyboard.press("Enter");
  await app.waitFor(deleteItem);
  await app.keyboard.press("End");
  await app.keyboard.press("Enter");
  await app.waitFor("text:Delete preset “other”?");
  await app.keyboard.press("Escape");
  expect(app.accessibility(preset("kit"))?.selected).toBe(true);
  expect(app.accessibility(preset("other"))).not.toBe(null);
  // Escape should restore keyboard focus to the menu trigger.
  await app.wait(80);
  await app.keyboard.press("Space");
  await app.waitFor(deleteItem);
  expect(app.accessibility("label:Actions for preset other")?.expanded).toBe(true);
  await app.keyboard.press("Escape");

  await app.rightClick(preset("other"));
  await app.press(deleteItem);
  await app.waitFor("id:registry-prompt");
  await app.waitFor("text:Delete preset “other”?");
  await app.press("id:registry-prompt >> role:button[Delete preset]");
  expect(app.accessibility(preset("other"))).toBe(null);
  expect(app.accessibility(preset("kit"))?.selected).toBe(true);
  await app.press("label:Actions for preset kit");
  await app.press(deleteItem);
  await app.waitFor("id:registry-prompt");
  await app.press("id:registry-prompt >> role:button[Delete preset]");
  await app.waitFor("id:presets-search");

  const askDeleteServer = async () => {
    await app.press("label:MCP Servers");
    await app.press("label:Actions for lookup");
    await app.press(deleteItem);
    await app.waitFor("text:Delete MCP server “lookup”?");
  };
  await askDeleteServer();
  expect(app.accessibility("role:button[Delete server]")?.disabled).toBe(true);
  await app.press("role:button[Edit preset servers]");
  await app.press("id:preset-mcp/lookup");
  await askDeleteServer();
  await app.press("role:button[Delete server]");
  expect(app.layout("id:server-card/lookup")).toBe(null);

  await app.press("id:recent-" + repo);
  await app.waitFor("id:resources-search");
  await app.hover("id:recent-" + repo);
  await app.press("label:Remove from recents: repo-gui");
  expect(app.accessibility("id:recent-" + repo)).toBe(null);
  expect(app.layout("id:resources-search")).not.toBe(null);
}
