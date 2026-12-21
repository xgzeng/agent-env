import { expect, open } from "nsh/test";

export async function checkGeometry(repo: string, names: readonly string[], width: number, colorScheme: "light" | "dark") {
  // Keep every row visible so Tab cannot scroll the switch between measurements.
  const app = await open(".", {
    platform: "macos", width, height: 2200, colorScheme,
    storage: { recent_projects: JSON.stringify([repo]) },
  });
  for (const [page, kind, search] of [
    ["label:Skill Library", "skill", "id:skill-library-search"],
    ["label:MCP Servers", "server", "label:Search servers"],
    ["id:sidebar-presets", "preset", "id:presets-search"],
  ]) {
    await app.press(page);
    await app.waitFor(search);
    let left = 0, right = 0, size = 0;
    // Append to the query so the same first card survives every filter.
    for (const [suffix, count] of [["grid", 5], ["ab", 3], ["c", 2], ["d", 1]] as const) {
      await app.type(search, suffix);
      const cards = names.map(name => app.layout("id:" + kind + "-card/" + name)).filter(card => card !== null);
      expect(cards.length).toBe(count);
      if (count === 5) {
        left = cards[0].x;
        right = cards[1].x;
        size = cards[0].width;
        expect(right > left + size && size > 0).toBe(true);
      }
      cards.forEach((card, i) => {
        expect(card.x).toBe(i % 2 ? right : left);
        expect(Math.abs(card.width - size) <= 1 && card.height > 0).toBe(true);
      });
    }
  }

  async function checkSwitch(selector: string) {
    await app.waitFor(selector);
    const checked = () => app.accessibility(selector)?.checked;
    const initial = checked();
    await app.hover(selector);
    expect(app.viewStyle(selector)?.backgroundColor ?? null).toBe(null);
    await app.press(selector);
    for (let i = 0; i < 30 && checked() === initial; i++) await app.wait(100);
    expect(checked()).not.toBe(initial);
    const before = app.layout(selector);
    await app.hover(selector);
    // The focused ring stays at full opacity even under the pointer.
    expect(app.viewStyle(selector)?.opacity).not.toBe(1);
    for (let step = 0; step < 70; step++) {
      await app.keyboard.press("Tab");
      if (app.viewStyle(selector)?.opacity === 1) break;
    }
    expect(app.viewStyle(selector)?.opacity).toBe(1);
    expect(app.layout(selector)).toEqual(before);
    expect(app.viewStyle(selector)?.backgroundColor ?? null).toBe(null);
    await app.keyboard.press("Space");
    for (let i = 0; i < 30 && checked() !== initial; i++) await app.wait(100);
    expect(checked()).toBe(initial);
  }

  await app.press("label:Open preset gridabcd");
  await app.waitFor("label:Include skill keep");
  expect(app.texts()).toContain("Included");
  expect(app.texts()).not.toContain("Enabled");
  expect(app.texts()).toContain("1 of 9 included");
  expect(app.texts()).toContain("0 of 8 included");
  expect(app.accessibility("id:preset-mcp/gridabcd")?.name).toBe("Include gridabcd");
  await checkSwitch("id:preset-skill/keep");
  await app.press("id:recent-" + repo);
  if (app.texts().includes("Initialize and open")) await app.press("text:Initialize and open");
  await app.waitFor("id:resources-search");
  await app.press("id:Preset//gridabcd/details");
  await app.waitFor("id:project-preset-skill/keep");
  expect(app.texts()).toContain("Enabled");
  expect(app.texts()).not.toContain("Included");
  await app.press("label:Back to project");
  await app.type("label:Search Resources", "no-such-resource");
  expect(app.texts()).toContain("No matching resources.");
  await app.keyboard.press("Meta+A");
  await app.keyboard.press("Backspace");
  await app.type("id:resources-search", "loose-skill");
  await checkSwitch("id:Skill//loose-skill/enabled");
}
