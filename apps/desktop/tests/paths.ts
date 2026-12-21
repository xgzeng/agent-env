import { expect, open } from "nsh/test";

export async function checkPaths(first: string, second: string, central: string, configured: string) {
  for (const theme_id of ["default", "graphite", "nord"]) {
    const dialog = await open(".", {
      platform: "macos", width: 900, height: 540, colorScheme: "light",
      storage: { theme_id, recent_projects: JSON.stringify([first]) },
    });
    await dialog.press("id:recent-" + first);
    await dialog.waitFor("id:apply-prompt");
    const light = dialog.viewStyle("id:apply-prompt")?.backgroundColor;
    await dialog.setColorScheme("dark");
    expect(dialog.viewStyle("id:apply-prompt")?.backgroundColor).not.toBe(light);
    await dialog.setColorScheme("light");
    expect(dialog.viewStyle("id:apply-prompt")?.backgroundColor).toBe(light);
    await dialog.keyboard.press("Escape");
    expect(dialog.layout("id:apply-prompt")).toBe(null);
    await dialog.quitRequest();
  }
  const app = await open(".", {
    platform: "macos", width: 900, height: 1000,
    storage: { recent_projects: JSON.stringify([first, second, configured]) },
  });
  const copy = async (name: string, full: string) => {
    const selector = "label:Copy " + name;
    await app.waitFor(selector);
    expect(app.accessibility(selector)?.description).toBe(full);
    await app.press(selector);
    expect(app.clipboard()).toBe(full);
  };
  for (const [project, folder] of [[first, "東京 A"], [second, "東京 B"]]) {
    await app.press("id:recent-" + project);
    await app.waitFor("id:apply-prompt");
    expect(app.texts()).toContain("…/" + folder + "/demo");
    expect(app.texts().some(line => line.includes(project))).toBe(false);
    await copy("project folder", project);
    await app.press("id:dialog-details-toggle");
    const destination = project + "/.agent-env.toml";
    expect(app.texts()).toContain("Manifest: " + destination);
    await copy("destination path", destination);
    await app.press("label:Reveal destination path");
    await app.waitFor("text:Cannot reveal this item. Check that it exists or copy the path.");
    if (project === first) await app.keyboard.press("Escape");
  }
  await app.press("text:Initialize and open");
  await copy("project path", second);
  expect(app.texts()).toContain("/…/東京 B/demo");
  await app.press("id:Skill/kit/keep/enabled");
  await app.press("id:Skill/kit/keep/details");
  await copy("project copy path", second + "/.agents/skills/keep");
  expect(app.texts()).toContain(".agents/skills/keep");
  await copy("central path", central);
  await app.press("id:recent-" + configured);
  await app.press("id:McpServer//loose-server/details");
  await copy("Codex config path", configured + "/.codex/config.toml");
  expect(app.texts()).toContain(".codex/config.toml");
}
