// @vitest-environment happy-dom
import { afterEach, describe, expect, it } from "vitest";
import { rootZoom, toCssPx } from "./css-zoom";

afterEach(() => { document.documentElement.style.zoom = ""; });

describe("root zoom conversion", () => {
  it("defaults to one for empty or invalid zoom", () => {
    expect(rootZoom()).toBe(1);
    document.documentElement.style.zoom = "garbage";
    expect(rootZoom()).toBe(1);
  });
  it("reads the root zoom and converts viewport pixels", () => {
    document.documentElement.style.zoom = "1.45";
    expect(rootZoom()).toBe(1.45);
    expect(toCssPx(145)).toBe(100);
  });
});
