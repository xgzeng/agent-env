import { expect, open } from "nsh/test";

export async function capture(dir: string, platform: "macos" | "linux", width: number,
  colorScheme: "dark" | "light", repo: string, empty: string) {
  const app = await open(".", {
    platform, width, height: width === 960 ? 740 : 1024, colorScheme,
    storage: { theme_id: "graphite", recent_projects: JSON.stringify([repo, empty]) },
  });
  const press = async (selector: string) => {
    await app.waitFor(selector);
    await app.press(selector);
  };
  const shot = async (step: number, selector: string) => {
    await app.waitFor(selector);
    await app.wait(150);
    if (dir) await app.screenshot(dir + "/" + String(step).padStart(2, "0") + ".png");
  };
  const escape = async () => { await app.keyboard.press("Escape"); };
  const back = () => press("id:breadcrumb-back");
  await shot(1, "label:Open Project…");
  await press("label:Theme and appearance");
  await shot(2, "text:Nord");
  await escape();
  await press("id:recent-" + empty);
  await shot(3, "id:apply-prompt");
  await escape();
  await press("id:recent-" + repo);
  await shot(4, "id:resources-search");
  await press("id:Skill/kit/keep/details");
  await shot(5, "label:Review keep");
  await back();
  await press("id:McpServer/servers/lookup/details");
  await shot(6, "id:project-mcp-detail/lookup/more");
  await press("id:project-mcp-detail/lookup/more");
  await press("text:Inspect server");
  await shot(7, "text:Overview");
  await back();
  await back();
  await press("text:Disable 1 server");
  await shot(8, "id:registry-prompt");
  await escape();
  await press("label:Skill Library");
  await shot(9, "id:skill-library-search");
  await press("label:Inspect skill keep");
  await shot(10, "id:breadcrumb-back");
  await press("label:MCP Servers");
  await shot(11, "id:server-card/lookup");
  await press("id:server-card/lookup >> text:lookup");
  await shot(12, "label:Command and arguments");
  await app.type("label:Description", " draft");
  await back();
  await shot(13, "id:registry-prompt");
  await press("text:Discard");
  await press("id:server-card/web >> text:web");
  await shot(14, "label:Endpoint");
  await back();
  await press("label:Actions for loose-server");
  await press("role:menuitem[Delete]");
  await shot(15, "id:registry-prompt");
  await escape();
  await press("id:sidebar-presets");
  await shot(16, "id:presets-search");
  await press("id:import-presets");
  await shot(17, "id:import-presets-dialog");
  await escape();
  await press("label:Open preset kit");
  await shot(18, "id:member-search");
  await press("label:Delete preset");
  await shot(19, "id:registry-prompt");
  await escape();
  await press("id:recent-" + repo);
  await press("id:project-refresh");
  await press("id:Skill/kit/keep/repair");
  await press("label:Review keep");
  await app.waitFor("id:review-skill-diff");
  await app.wait(300);
  await press("role:button[Overwrite local edits]");
  await shot(20, "id:apply-prompt");
  await escape();
  expect(app.layout("id:apply-prompt")).toBe(null);
}
