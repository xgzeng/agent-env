import { expect, open } from "nsh/test";

export async function checkSkillLibrary(repo: string) {
  const app = await open(".", {
    platform: "macos",
    width: 1120,
    height: 820,
    storage: { recent_projects: JSON.stringify([repo]) },
  });

  await app.press("label:Skill Library");
  await app.waitFor("id:skill-library-search");

  expect(app.texts()).toContain("Skill Library");
  expect(app.texts()).toContain("keep");
  expect(app.texts()).toContain("lookup");
  expect(app.texts()).toContain("loose-skill");
  expect(app.texts()).toContain("Skill description for keep");

  // Search narrows the card grid
  await app.type("id:skill-library-search", "loose");
  expect(app.texts()).toContain("loose-skill");
  expect(app.texts()).not.toContain("Skill description for keep");
  await app.keyboard.press("Meta+A");
  await app.keyboard.press("Backspace");

  // Scope filter chips
  await app.press("text:Standalone · 1");
  expect(app.texts()).toContain("loose-skill");
  expect(app.texts()).not.toContain("Skill description for keep");
  await app.press("text:All · 4");

  // Open a skill card and verify read-only detail page + SKILL.md rendering
  await app.press("label:Inspect skill keep");
  await app.waitFor("text:SKILL.MD");
  expect(app.texts()).toContain("READ-ONLY · SKILLS MANAGER");
  await app.press("label:Back to Skill Library");
  await app.waitFor("id:skill-library-search");

  // Open a read-only skill preset from the sidebar PRESETS section
  await app.press("text:kit");
  await app.waitFor("text:READ-ONLY · SKILLS MANAGER");
  expect(app.texts()).toContain("Managed in Skills Manager");
  await app.press("label:Inspect skill keep");
  await app.waitFor("text:SKILL.MD");
  await app.press("label:Back to preset");
  await app.waitFor("text:Managed in Skills Manager");
}
