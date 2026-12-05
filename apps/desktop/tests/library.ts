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
  const status = (row: string, label: string) =>
    expect(app.accessibility("id:" + row + "/status")?.name).toBe(label);
  const skill = "Skill/kit/lookup";
  const keep = "Skill/kit/keep";
  const preset = "SkillPreset//kit";
  const servers = "McpPreset//servers";
  const server = "McpServer/servers/lookup";

  expect(app.accessibility("id:project-save")).toBe(null);
  if (phase === 1) {
    expect(app.accessibility("id:recent-" + repo)?.selected).toBe(true);
    expect(app.accessibility("id:" + keep + "/enabled")).toMatchObject({
      role: "switch", name: "keep · Skill in kit", checked: "false",
    });
    expect(app.accessibility("id:" + preset + "/expand")).toMatchObject({
      role: "button", expanded: true,
    });
    await app.press("label:Type");
    await app.press("role:option[MCP server]");
    expect(app.accessibility("id:" + keep + "/enabled")).toBe(null);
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
    await app.keyboard.press("Meta+A");
    await app.keyboard.press("Backspace");
    await app.press("id:" + preset + "/expand");
    await toggle(preset);
    status(keep, "Deployed");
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
    status(skill, "Deployed");
    status(server, "No eligible target");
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
    status(keep, "Deployed");
    status(server, "No eligible target");
  } else if (phase === 6) {
    await toggle(keep);
    expect(checked(keep)).toBe(false);
    await toggle(keep);
    status(keep, "Deployed");
    await toggle(skill);
    status(skill, "Deployed");
  } else if (phase === 7) {
    expect(app.texts()).toContain("Registry unavailable");
    await toggle(skill);
    expect(checked(skill)).toBe(false);
    await toggle(skill);
    status(skill, "Deployed");
  } else if (phase === 8) {
    await toggle(keep);
    await app.waitFor("id:apply-prompt");
    await app.press("id:apply-prompt >> text:Cancel");
    status(keep, "Modified");
    await toggle(keep);
    await app.press("id:apply-prompt >> text:Apply");
    expect(checked(keep)).toBe(false);
    await toggle(keep);
    status(keep, "Deployed");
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
    expect(relaunched.accessibility("id:" + keep + "/status")?.name).toBe("Needs repair");
    expect(relaunched.accessibility("id:" + skill + "/status")?.name).toBe("Needs repair");
  }
}
