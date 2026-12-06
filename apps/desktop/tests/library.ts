import { expect, open } from "nsh/test";

export async function checkProject(repo: string, phase: number, other?: string) {
  const app = await open(".", {
    platform: "macos", width: 1120, height: 1000,
    storage: { recent_projects: JSON.stringify(other ? [repo, other] : [repo]) },
  });
  const selectProject = (session: typeof app, path: string) => session.press("id:recent-" + path);
  await selectProject(app, repo);
  await app.waitFor("id:library-search");
  const toggle = (row: string) => app.press("id:" + row + "/enabled");
  const checked = (row: string) => app.accessibility("id:" + row + "/enabled")?.checked === "true";
  const warning = (row: string) => app.accessibility("id:" + row + "/warning");
  const status = async (row: string, label: string) => {
    await app.press("id:" + row + "/details");
    await app.waitFor("text:" + label);
    await app.press("text:Back to project");
  };
  const skill = "Skill/kit/lookup";
  const keep = "Skill/kit/keep";
  const preset = "SkillPreset//kit";
  const servers = "McpPreset//servers";
  const server = "McpServer/servers/lookup";
  const others = "id:others/expand";
  const looseSkill = "id:Skill//loose-skill/enabled";
  const looseServer = "id:McpServer//loose-server/enabled";

  expect(app.accessibility("id:project-save")).toBe(null);
  if (phase === 1) {
    expect(app.texts()).not.toContain("Library");
    expect(app.texts()).not.toContain("Status");
    expect(app.texts()).not.toContain("Item");
    expect(app.texts()).not.toContain("Enabled");
    for (const type of ["Skill", "Skill preset", "MCP server", "MCP preset"]) {
      expect(app.texts()).not.toContain(type);
    }
    expect(app.texts()).toContain("Skill description for keep");
    expect(app.texts()).toContain("Preset description for kit");
    expect(app.texts()).toContain("MCP description for lookup");
    expect(app.texts()).toContain("Use both MCP servers");
    expect(warning(keep)).toBe(null);
    expect(app.accessibility("id:recent-" + repo)?.selected).toBe(true);
    expect(app.accessibility("id:" + keep + "/enabled")).toMatchObject({
      role: "switch", name: "keep · Skill in kit", checked: "false",
    });
    expect(app.accessibility("id:" + preset + "/expand")).toMatchObject({
      role: "button", expanded: true,
    });
    expect(app.accessibility(others)?.expanded).toBe(true);
    expect(app.accessibility(looseSkill)?.checked).toBe("false");
    expect(app.accessibility(looseServer)?.checked).toBe("false");
    await app.press(others);
    expect(app.accessibility(others)?.expanded).toBe(false);
    expect(app.accessibility(looseSkill)).toBe(null);
    expect(app.accessibility(looseServer)).toBe(null);
    await app.press(others);
    await app.press("label:Type");
    await app.press("role:option[MCP server]");
    expect(app.accessibility("id:" + keep + "/enabled")).toBe(null);
    expect(app.accessibility(looseSkill)).toBe(null);
    expect(app.accessibility(looseServer)?.checked).toBe("false");
    expect(checked(server)).toBe(false);
    await app.press("label:Type");
    await app.press("text:All");
    await app.press("label:Status");
    await app.press("text:Project Enabled");
    expect(app.texts()).toContain("No matching Library items.");
    await app.press("label:Status");
    await app.press("text:All");
    await app.press("id:" + preset + "/expand");
    expect(app.accessibility("id:" + preset + "/expand")?.expanded).toBe(false);
    await app.type("id:library-search", "keep");
    expect(checked(keep)).toBe(false);
    expect(app.accessibility(others)).toBe(null);
    await app.keyboard.press("Meta+A");
    await app.keyboard.press("Backspace");
    await app.press("id:" + preset + "/expand");
    await toggle(preset);
    expect(warning(keep)).toBe(null);
    await status(keep, "Deployed");
    expect(app.accessibility("id:" + keep + "/sync")).toBe(null);
    await app.press("id:" + keep + "/details");
    await app.waitFor("text:Back to project");
    await app.press("text:Back to project");
    expect(app.accessibility("id:target-agent-cursor")).toMatchObject({
      role: "checkbox", name: "Cursor", checked: "true",
    });
    expect(app.texts()).not.toContain("Cursor");
    expect(app.accessibility("label:Details for Cursor")).toBe(null);
    await app.press("text:Git tracking");
    await app.waitFor("text:Back to project");
    await app.press("text:Back to project");
    await toggle(servers);
    await toggle(skill);
    expect(checked(server)).toBe(true);
    await toggle(server);
    expect(checked(server)).toBe(false);
  } else if (phase === 2) {
    await toggle(skill);
    await toggle(server);
    expect(warning(skill)).toBe(null);
    expect(warning(server)?.name).toBe("No eligible target");
    await status(skill, "Deployed");
    await status(server, "No eligible target");
  } else if (phase === 3) {
    await toggle(preset);
    await toggle(servers);
  } else if (phase === 4) {
    await toggle(servers);
    await toggle("McpServer/servers/extra");
    await toggle("McpServer/servers/extra");
    await toggle(keep);
    await app.press("label:Cursor");
    await app.press("label:Manage .gitignore");
    expect(app.accessibility("id:target-agent-cursor")).toMatchObject({
      name: "Cursor", checked: "false",
    });
    expect(checked(keep)).toBe(true);
  } else if (phase === 5) {
    expect(checked(keep)).toBe(true);
    expect(checked(server)).toBe(true);
    await status(keep, "Deployed");
    await status(server, "No eligible target");
  } else if (phase === 6) {
    await toggle(keep);
    expect(checked(keep)).toBe(false);
    await toggle(keep);
    await status(keep, "Deployed");
    await toggle(skill);
    await status(skill, "Deployed");
  } else if (phase === 7) {
    await app.waitFor("text:Reload");
    await toggle(skill);
    expect(checked(skill)).toBe(false);
    await toggle(skill);
    await status(skill, "Deployed");
  } else if (phase === 8) {
    await toggle(keep);
    await app.waitFor("id:apply-prompt");
    await app.press("id:apply-prompt >> text:Cancel");
    expect(warning(keep)?.name).toBe("Modified");
    await status(keep, "Modified");
    await toggle(keep);
    await app.press("id:apply-prompt >> text:Apply");
    expect(checked(keep)).toBe(false);
    await toggle(keep);
    await status(keep, "Deployed");
  } else if (phase === 11 && other) {
    const storage = app.storage();
    await selectProject(app, other);
    expect(JSON.parse(app.storage().recent_projects)).toEqual([repo, other]);
    await app.quitRequest();
    expect(app.quit()).toBe(true);
    const relaunched = await open(".", { platform: "macos", storage });
    expect(relaunched.texts()).toContain("Projects");
    expect(relaunched.texts().indexOf("repo-gui")).toBeLessThan(relaunched.texts().indexOf("repo-tui"));
    await selectProject(relaunched, repo);
    for (const scheme of ["dark", "light"] as const) {
      await relaunched.setColorScheme(scheme);
      expect(relaunched.accessibility("id:" + keep + "/enabled")?.checked).toBe("true");
    }
    expect(relaunched.accessibility("id:" + keep + "/sync")).toBe(null);
    expect(relaunched.accessibility("id:" + keep + "/warning")?.name).toBe("Needs repair");
    expect(relaunched.accessibility("id:" + skill + "/warning")?.name).toBe("Needs repair");
  }
}
