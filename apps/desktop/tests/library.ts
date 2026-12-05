import { expect, open } from "nsh/test";

export async function checkProject(repo: string, phase: number, other?: string) {
  const app = await open(".", {
    platform: "macos", width: 1120, height: 1000,
    storage: { recent_projects: JSON.stringify(other ? [repo, other] : [repo]) },
  });
  await app.press("id:recent-" + repo);
  await app.waitFor("id:library-search");
  const use = (row: string) => app.press("id:" + row + "/use");
  const checked = (row: string) => app.accessibility("id:" + row + "/use")?.checked === "true";
  const status = (row: string, label: string) =>
    expect(app.accessibility("id:" + row + "/status")?.name).toBe(label);
  const skill = "Skill/kit/lookup";
  const keep = "Skill/kit/keep";
  const preset = "SkillPreset//kit";
  const servers = "McpPreset//servers";
  const server = "McpServer/servers/lookup";
  if (other && phase >= 7) {
    const switchProject = () => app.press("id:recent-" + other);
    const choose = (label: string) => app.press("id:save-prompt >> text:" + label);
    if (phase === 9 || phase === 10) {
      await app.press("label:Manage .gitignore");
      if (phase === 9) {
        await app.window("main").pressClose();
        await choose("Discard");
        expect(app.window("main").state()).toBe(null);
      } else {
        await app.quitRequest();
        await choose("Save");
        expect(app.quit()).toBe(true);
      }
      return;
    }
    if (phase === 7) {
      await app.press("label:Manage .gitignore");
      await app.window("main").pressClose();
      await app.waitFor("text:Save changes before closing?");
      await choose("Cancel");
      await app.quitRequest();
      await app.waitFor("text:Save changes before quitting?");
      await choose("Cancel");
      await switchProject();
      await choose("Save");
      expect(app.accessibility("id:save-prompt")).toBe(null);
      expect(app.texts()).toContain(repo);
      expect(app.texts()).toContain("Pending");
      await app.press("text:Discard");
      await app.press("label:Manage .gitignore");
      await switchProject();
      await choose("Discard");
      await app.waitUntil(() => app.texts().includes(other));
    } else {
      await app.press("id:" + keep + "/details");
      await app.press("text:Queue skill update");
      await app.press("text:Back to project");
      await switchProject();
      await choose("Save");
      await app.waitFor("text:Save over local changes?");
      await choose("Cancel");
      expect(app.accessibility("id:save-prompt")).toBe(null);
      expect(app.texts()).toContain(repo);
      status(keep, "Pending");
      await switchProject();
      await choose("Save");
      await choose("Confirm save");
      await app.waitUntil(() => app.texts().includes(other));
    }
    return;
  }
  if (phase === 1) {
    status(keep, "Available");
    expect(app.accessibility("id:" + keep + "/use")).toMatchObject({
      role: "checkbox", name: "Use keep · Skill in kit", checked: "false",
    });
    expect(app.accessibility("id:" + preset + "/expand")).toMatchObject({
      role: "button", expanded: true,
    });
    await app.press("label:Type");
    await app.press("text:MCP server");
    expect(app.accessibility("id:" + keep + "/use")).toBe(null);
    expect(checked(server)).toBe(false);
    await app.press("label:Type");
    await app.press("text:All");
    await app.press("label:Status");
    await app.press("text:Project Enabled");
    expect(app.texts()).toContain("No matching Library items.");
    await app.press("label:Status");
    await app.press("text:All");
    await app.press("id:" + preset + "/expand");
    expect(app.accessibility("id:" + keep + "/use")).toBe(null);
    expect(app.accessibility("id:" + preset + "/expand")?.expanded).toBe(false);
    await app.type("id:library-search", "keep");
    expect(checked(keep)).toBe(false);
    await app.keyboard.press("Meta+A");
    await app.keyboard.press("Backspace");
    await app.press("id:" + preset + "/expand");
    await use(preset);
    status(keep, "Pending");
    await app.press("id:" + keep + "/details");
    await app.waitFor("text:Back to project");
    await app.press("text:Back to project");
    await app.press("label:Details for Cursor");
    await app.waitFor("text:Agent ID · cursor");
    await app.press("text:Back to project");
    await app.press("text:Git tracking");
    await app.waitFor("text:Back to project");
    await app.press("text:Back to project");
    await app.press("text:Refresh");
    status(keep, "Pending");
    await app.type("id:library-search", "shared");
    await use("Skill/kit/shared");
    await app.clear("id:library-search");
    expect(checked("Skill/other/shared")).toBe(false);
    status("Skill/other/shared", "Pending");
    await app.press("text:Sync");
    await app.press("text:Discard");
    status(keep, "Available");
    await use(preset);
    await use(servers);
    await use(skill);
    expect(checked(server)).toBe(true);
    await use(server);
  } else if (phase === 2) {
    await use(skill);
    await use(server);
    status(server, "Pending");
  } else if (phase === 3) {
    await use(preset);
    await use(servers);
  } else if (phase === 4) {
    await use(servers);
    await use("McpServer/servers/extra");
    await use("McpServer/servers/extra");
    status("McpServer/servers/extra", "Pending");
    await use(keep);
    await app.press("label:Cursor");
    await app.press("label:Manage .gitignore");
    expect(app.accessibility("label:Cursor")?.name).toBe("Cursor");
    expect(checked(keep)).toBe(true);
  } else if (phase === 6) {
    await app.press("id:" + keep + "/details");
    await app.press("text:Queue skill update");
    await app.waitFor("text:Skill update pending");
    await app.press("text:Back to project");
    status(keep, "Pending");
    await use(skill);
    await app.press("text:Refresh");
    status(keep, "Pending");
    status(skill, "Pending");
    await app.press("text:Save");
    status(keep, "Deployed");
    status(skill, "Deployed");
    return;
  } else {
    expect(checked(keep)).toBe(true);
    expect(checked(server)).toBe(true);
    status(keep,"Deployed");
    status(server,"No eligible target");
    return;
  }
  await app.press("text:Save");
  if (phase === 1 || phase === 2) status(keep, "Deployed");
  if (phase === 2 || phase === 3) status(server, "No eligible target");
  expect(app.texts().includes("Pending")).toBe(false);
}


export async function checkRelaunchAndSync(repo: string, other: string) {
  const app = await open(".", {
    platform: "macos", storage: { recent_projects: JSON.stringify([repo, other]) },
  });
  const selectProject = (session: typeof app, path: string) => session.press("id:recent-" + path);
  const keep = "id:Skill/kit/keep/use";
  await selectProject(app, repo);
  expect(app.accessibility(keep)?.checked).toBe("true");
  await app.press(keep);
  expect(app.accessibility(keep)?.checked).toBe("false");
  await selectProject(app, other);
  await app.press("id:save-prompt >> text:Discard");
  await app.waitUntil(() => app.texts().includes(other));
  expect(app.accessibility(keep)?.checked).toBe("true");
  expect(app.texts().includes("Pending")).toBe(false);
  const storage = app.storage();
  expect(JSON.parse(storage.recent_projects)).toEqual([other, repo]);
  await app.quitRequest();
  expect(app.quit()).toBe(true);

  const relaunched = await open(".", { platform: "macos", storage });
  expect(relaunched.texts()).toContain("Open a project to view its Library.");
  expect(relaunched.accessibility("id:recent-" + other)?.name).toBe(other);
  expect(relaunched.accessibility("id:recent-" + repo)?.name).toBe(repo);
  await selectProject(relaunched, repo);
  for (const scheme of ["dark", "light"] as const) {
    await relaunched.setColorScheme(scheme);
    expect(relaunched.accessibility(keep)?.checked).toBe("true");
  }
  await relaunched.press("text:Sync");
  await relaunched.press("text:Save");
  expect(relaunched.texts().includes("Pending")).toBe(false);
  expect(relaunched.accessibility("id:Skill/kit/keep/status")?.name).toBe("Deployed");
}
