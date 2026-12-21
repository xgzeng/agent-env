import { expect, open } from "nsh/test";

export async function connection(command: string) {
  const app = await open(".", { platform: "macos", width: 960, height: 600 });
  const save = () => app.accessibility("role:button[Save]")?.disabled;
  const field = "label:Command and arguments";
  const replace = async (target: string, value: string) => {
    await app.type(target, "");
    await app.keyboard.press("Meta+A");
    await app.paste(target, {text: value});
  };
  const run = () => app.press("id:test-connection");
  await app.press("label:MCP Servers");
  await app.press("id:server-card/lookup >> text:lookup");
  expect(save()).toBe(true);
  await replace("label:Name", "edited");
  expect(save()).toBe(false);
  await replace("label:Name", "lookup");
  expect(save()).toBe(true);
  await replace(field, command + " invalid");
  await replace("label:Name", "bad name");
  await run();
  await app.waitFor("text:Enter a server name using letters, digits, hyphens or underscores.");
  await replace("label:Name", "lookup");
  await replace(field, command + " slow");
  await run();
  await app.waitFor("text:Testing connection…");
  await app.wait(200);
  await replace(field, command + " retry");
  expect(app.texts()).not.toContain("Testing connection…");
  await run();
  const success = "Connected · 0 tools · 0 resources · 0 prompts";
  await app.waitFor("text:" + success);
  await replace("label:Description", "new description");
  await app.wait(1100);
  expect(app.texts()).not.toContain(success);
  await app.press("id:breadcrumb-back");
  await app.press("text:Discard");
  expect(app.texts()).not.toContain("Available");
  await app.press("label:Actions for broken");
  await app.press("role:menuitem[Inspect]");
  await app.waitFor("text:Edit server");
  expect(app.texts().some(s => s.includes("UNSET_TEST_MCP_VARIABLE"))).toBe(false);
  for (const tab of ["Overview", "Tools", "Resources", "Prompts"]) {
    expect(app.accessibility("role:button[" + tab + "]")?.disabled).toBe(true);
  }
  await app.press("text:Re-inspect");
  await app.waitFor("text:Edit server");
  await app.press("text:Edit server");
  await app.waitFor(field);
}
