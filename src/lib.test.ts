import { expect, test } from "vitest";
import packs from "../core/src/models.json";
import { clock, dayLabel, hostOf, languageName, splitList } from "./lib";

test("every language has a readable name", () => {
  for (const code of packs.filter((p) => p.file.endsWith(".tzf")).flatMap((p) => p.languages)) {
    expect(languageName(code), code).toMatch(/^[A-Z]/);
  }
  expect(languageName("sr-Latn")).toBe("Serbian (Latin)");
  expect(languageName("no-Bokmål")).toBe("Norwegian (Bokmål)");
});

test("formatting", () => {
  expect(clock(65_400)).toBe("1:05");
  expect(splitList(" cooper netties, , kuber ")).toEqual(["cooper netties", "kuber"]);
  expect(hostOf("https://api.openai.com/v1")).toBe("api.openai.com");
  const now = new Date(2027, 0, 2, 0, 5).getTime();
  expect(dayLabel(now - 10 * 60_000, now)).toBe("Yesterday");
  expect(dayLabel(now, now)).toBe("Today");
});
