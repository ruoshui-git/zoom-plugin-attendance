// @vitest-environment happy-dom
import { afterEach, describe, expect, it } from "vitest";
import { cleanup, render, screen } from "@testing-library/svelte";
import ProofGallery from "./ProofGallery.svelte";

describe("ProofGallery", () => {
  afterEach(cleanup);
  it("says there are no captures instead of showing only the note", () => {
    render(ProofGallery, { captures: [], instanceId: "i" });
    expect(screen.getByText("No proof captures yet")).toBeTruthy();
  });
});
