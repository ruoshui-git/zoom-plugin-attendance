// @vitest-environment happy-dom
import { afterEach, expect, it } from "vitest";
import { cleanup, fireEvent, render, within } from "@testing-library/svelte";
import GroupPatternEditor from "./GroupPatternEditor.svelte";

afterEach(cleanup);

it("keeps individual duplicate chips and focuses the moved chip's available move button", async () => {
  const { container } = render(GroupPatternEditor, { label: "Sort order", values: [" A ", " A ", "B"], groups: [], reorder: true });
  const [first, second, last] = Array.from(container.querySelectorAll("li"));
  const up = within(second).getByRole<HTMLButtonElement>("button", { name: /Move A up/ });
  const down = within(second).getByRole<HTMLButtonElement>("button", { name: /Move A down/ });
  up.focus();
  await fireEvent.click(up);
  expect(Array.from(container.querySelectorAll("li"))).toEqual([second, first, last]);
  expect(container.querySelector("li")).toBe(second);
  expect(up.disabled).toBe(true);
  expect(document.activeElement).toBe(down);

  await fireEvent.click(down);
  expect(Array.from(container.querySelectorAll("li"))).toEqual([first, second, last]);
  expect(document.activeElement).toBe(down);
  await fireEvent.click(down);
  expect(Array.from(container.querySelectorAll("li"))).toEqual([first, last, second]);
  expect(down.disabled).toBe(true);
  expect(document.activeElement).toBe(up);
  await fireEvent.click(within(first).getByRole("button", { name: /Remove A/ }));
  expect(Array.from(container.querySelectorAll("li"))).toEqual([last, second]);
  expect(second.textContent).toContain(" A ");
});
