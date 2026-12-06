import { describe, expect, it } from "vitest";
import { nextVisibleLimit } from "./useProgressiveSlice";

describe("useProgressiveSlice", () => {
  it("advances visible limit by step and caps at total length", () => {
    expect(nextVisibleLimit(36, 120, 24)).toBe(60);
    expect(nextVisibleLimit(100, 120, 24)).toBe(120);
    expect(nextVisibleLimit(36, 0, 24)).toBe(0);
  });
});
