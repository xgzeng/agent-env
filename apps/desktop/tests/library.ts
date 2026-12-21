import { expect, open } from "nsh/test";

export async function checkProject(repo: string, phase: number, other?: string) {
  const app = await open(".", {
    platform: "macos", width: 1120, height: 1000,
    storage: { recent_projects: JSON.stringify(other ? [repo, other] : [repo]) },
  });
  const selectProject = (session: typeof app, path: string) => session.press("id:recent-" + path);
  await selectProject(app, repo);
  await app.waitFor("id:resources-search");
  const toggle = (row: string) => app.press("id:" + row + "/enabled");
  const checked = (row: string) => app.accessibility("id:" + row + "/enabled")?.checked === "true";
  const warning = (row: string) => app.accessibility("id:" + row + "/warning");
  const status = async (row: string, label: string) => {
    await app.press("id:" + row + "/details");
    await app.waitFor("text:" + label);
    await app.press("label:Back to project");
  };
  const skill = phase === 7 ? "Skill//lookup" : "Skill/kit/lookup";
  const keep = "Skill/kit/keep";
  const preset = "Preset//kit";
  const servers = "Preset//servers";
  const server = "McpServer/servers/lookup";
  const others = "id:others/expand";
  const looseSkill = "id:Skill//loose-skill/enabled";
  const looseServer = "id:McpServer//loose-server/enabled";

  expect(app.accessibility("id:project-save")).toBe(null);
  if (phase === 1) {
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
    await app.press("id:filter-type-MCP Servers");
    expect(app.accessibility("id:" + keep + "/enabled")).toBe(null);
    expect(app.accessibility(looseSkill)).toBe(null);
    expect(app.accessibility(looseServer)?.checked).toBe("false");
    expect(checked(server)).toBe(false);
    await app.press("id:filter-type-All");
    expect(app.accessibility("id:filter-status-Enabled")?.disabled).toBe(true);
    await app.press("id:" + preset + "/expand");
    expect(app.accessibility("id:" + preset + "/expand")?.expanded).toBe(false);
    await app.type("id:resources-search", "keep");
    await app.waitFor("text:All (1)");
    expect(checked(keep)).toBe(false);
    expect(app.accessibility(others)).toBe(null);
    await app.keyboard.press("Meta+A");
    await app.keyboard.press("Backspace");
    await app.waitFor(others);
    await app.press("id:" + preset + "/expand");
    await toggle(preset);
    expect(warning(keep)).toBe(null);
    await status(keep, "Deployed");
    expect(app.accessibility("id:" + keep + "/sync")).toBe(null);
    await app.press("id:" + keep + "/details");
    await app.waitFor("label:Back to project");
    await app.press("label:Back to project");
    expect(app.accessibility("id:target-agent-codex")).toMatchObject({
      role: "checkbox", name: "Codex", checked: "true",
    });
    expect(app.texts()).not.toContain("Codex");
    expect(app.accessibility("label:Details for Codex")).toBe(null);
    await toggle(servers);
    await toggle(skill);
    expect(checked(server)).toBe(true);
    await toggle(server);
    expect(checked(server)).toBe(false);
  } else if (phase === 2) {
    await toggle(skill);
    await toggle(server);
    expect(warning(skill)).toBe(null);
    expect(warning(server)).toBe(null);
    await status(skill, "Deployed");
    await status(server, "Deployed");
  } else if (phase === 3) {
    await toggle(preset);
    await toggle(servers);
  } else if (phase === 4) {
    await toggle(servers);
    await toggle("McpServer/servers/extra");
    await toggle("McpServer/servers/extra");
    await toggle(keep);
    await app.press("id:target-agent-codex");
    await app.press("id:target-agent-codex");
    await app.press("label:Git ignore skills");
    expect(app.accessibility("id:target-agent-codex")).toMatchObject({
      name: "Codex", checked: "true",
    });
    expect(checked(keep)).toBe(true);
  } else if (phase === 5) {
    expect(checked(keep)).toBe(true);
    expect(checked(server)).toBe(true);
    await status(keep, "Deployed");
    await status(server, "Deployed");
  } else if (phase === 6) {
    await toggle(keep);
    expect(checked(keep)).toBe(false);
    await toggle(keep);
    await status(keep, "Deployed");
    await toggle(skill);
    await status(skill, "Deployed");
  } else if (phase === 7) {
    await app.waitFor("text:Refresh");
    await toggle(skill);
    expect(checked(skill)).toBe(true);
    await app.press("id:project-refresh");
    expect(checked(skill)).toBe(true);
  } else if (phase === 8) {
    await toggle(keep);
    await app.waitFor("id:apply-prompt");
    await app.press("id:apply-prompt >> text:Cancel");
    expect(warning(keep)?.name).toBe("Modified");
    await status(keep, "Modified");
    await toggle(keep);
    await app.press("id:apply-prompt >> text:Overwrite local edits");
    expect(checked(keep)).toBe(false);
    await toggle(keep);
    await status(keep, "Deployed");
  } else if (phase === 12) {
    await app.press("text:Disable 1 server");
    await app.waitFor("id:registry-prompt");
    await app.keyboard.press("Escape");
    await app.press("text:Disable 1 server");
    await app.press("id:registry-prompt >> role:button[Disable 1 server]");
    await app.press("id:project-refresh");
    expect(app.texts()).not.toContain("Disable 1 server");
  } else if (phase === 13) {
    await app.press("id:project-show-only-issues");
    await app.waitFor("id:project-repair-all");
    await app.press("id:project-repair-all");
    await app.press("id:project-refresh");
    expect(app.layout("id:project-repair-all")).toBe(null);
  } else if (phase === 11 && other) {
    const storage = app.storage();
    await selectProject(app, other);
    expect(JSON.parse(app.storage().recent_projects)).toEqual([repo, other]);
    await app.quitRequest();
    expect(app.quit()).toBe(true);
    const relaunched = await open(".", { platform: "macos", storage });
    expect(relaunched.texts()).toContain("PROJECTS");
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
