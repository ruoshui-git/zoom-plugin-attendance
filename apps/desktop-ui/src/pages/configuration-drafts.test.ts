// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import ConfigurationPage from "./ConfigurationPage.svelte";
import { loadConfig, reloadGroupConfiguration } from "../lib/api";
import { configs, configRevision, configTab, language } from "../lib/stores";

const person = (personId: number, canonicalName: string, group: string) => ({
  personId, canonicalName, group, pinyin: "stored", active: true, createdAt: "2026-12-01T12:00:00Z",
});
const profile = (id: string, name: string) => ({
  id, name, description: "Before", includedSubgroups: [" A ", "A", "A*"], groupSortOrder: [" old, code ", " old, code "],
  lateAfterMinutes: 10, returnWindowMinutes: 8, meetingIds: ["001"], topicKeywords: [], active: true,
});
const groups = (...codes: string[]) => codes.map((code) => ({ code, name: "" }));

type Key = "roster" | "profiles" | "groups" | "aliases" | "settings";
function fixture(tab: "roster" | "profiles") {
  const initial: Record<Key, any> = {
    roster: [person(1, "Avery", "A"), person(2, "Blair", "C")], profiles: [profile("p1", "Class"), profile("p2", "Office")],
    groups: groups("A", "C", "D"), aliases: [], settings: {},
  };
  const docs = Object.fromEntries(Object.entries(initial).map(([key, value]) => [key, { revision: 1, value }])) as Record<Key, { revision: number; value: any }>;
  const writes: { key: Key; revision: number; value: any[] }[] = [];
  vi.stubGlobal("fetch", vi.fn(async (url: string, options?: RequestInit) => {
    if (url === "/api/meetings") return Response.json([]);
    const key = url.split("/").at(-1) as Key;
    if (!(key in docs)) return new Response(null, { status: 404 });
    if (options?.method === "PUT") {
      const { revision, value } = JSON.parse(String(options.body));
      writes.push({ key, revision, value });
      if (docs[key].revision !== revision) return Response.json({ error: "stale_revision", revision: docs[key].revision }, { status: 409 });
      docs[key] = { revision: revision + 1, value };
    }
    return Response.json(docs[key]);
  }));
  configs.set(initial);
  configRevision.set({ roster: 1, profiles: 1, groups: 1, aliases: 1, settings: 1 });
  configTab.set(tab);
  language.set("en");
  render(ConfigurationPage);
  return { docs, writes, initial };
}
const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
const click = (name: string) => fireEvent.click(button(name));
const input = (name: string, value: string) => fireEvent.input(screen.getByLabelText(name), { target: { value } });
const saveReady = (name: string) => waitFor(() => expect(button(name).disabled).toBe(false));

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

it("retries a stale roster edit by person ID, preserving a cascade and unrelated concurrent fields", async () => {
  const { docs, writes, initial } = fixture("roster");
  await fireEvent.click(screen.getByText("Avery"));
  await input("Canonical name *", "Avery Edited");
  docs.roster = { revision: 2, value: [{ ...initial.roster[1], active: false }, { ...initial.roster[0], group: "B", pinyin: "concurrent", active: false, updatedAt: "2026-12-02T12:00:00Z" }] };
  docs.groups = { revision: 2, value: groups("B", "C", "D") };
  await click("Save");
  await screen.findByText("Data changed in another window. Please retry.");
  await saveReady("Save");
  expect((screen.getByLabelText("Canonical name *") as HTMLInputElement).value).toBe("Avery Edited");
  await click("Save");
  expect(writes.map((write) => write.revision)).toEqual([1, 2]);
  expect(writes[1].value).toMatchObject([
    { personId: 2, canonicalName: "Blair", group: "C", active: false },
    { personId: 1, canonicalName: "Avery Edited", group: "B", pinyin: "concurrent", active: false },
  ]);
  await waitFor(() => expect(screen.queryByRole("button", { name: "Save" })).toBeNull());
});

it("blocks a removed roster choice after an unsolicited refresh and lets the operator reselect", async () => {
  const { docs, writes, initial } = fixture("roster");
  await fireEvent.click(screen.getByText("Avery"));
  await click("Group code, A");
  await click("C");
  docs.roster = { revision: 2, value: [initial.roster[0], { ...initial.roster[1], group: "" }] };
  docs.groups = { revision: 2, value: groups("A", "D") };
  await reloadGroupConfiguration();
  await click("Save");
  expect(await screen.findByText("Group “C” no longer exists. Choose a group again.")).toBeTruthy();
  expect(writes).toHaveLength(0);
  await click("Group code, C");
  await click("D");
  await click("Save");
  expect(writes[0]).toMatchObject({ key: "roster", revision: 2, value: [{ personId: 1, group: "D" }, { personId: 2, group: "" }] });
  await waitFor(() => expect(screen.queryByRole("button", { name: "Save" })).toBeNull());
});

it("keeps bulk roster assignments fresh and requires review when a selected ID was deleted", async () => {
  const { docs, writes, initial } = fixture("roster");
  await click("Bulk Select");
  await click("Select all filtered");
  await click("Bulk edit");
  const status = screen.getByLabelText<HTMLSelectElement>("Active status");
  const query = status.querySelector.bind(status);
  // Happy DOM omits selected options from :checked, which Svelte uses for select bindings.
  vi.spyOn(status, "querySelector").mockImplementation((selector) => selector === ":checked" ? status.selectedOptions[0] ?? null : query(selector));
  await fireEvent.change(status, { target: { value: "false" } });
  docs.roster = { revision: 2, value: [{ ...initial.roster[0], group: "B" }, person(3, "Casey", "D")] };
  docs.groups = { revision: 2, value: groups("B", "D") };
  await loadConfig();
  await click("Apply");
  expect((await screen.findByRole("alert")).textContent).toContain("Selected people were deleted (2)");
  expect(writes).toHaveLength(0);
  await click("Apply");
  expect(writes[0]).toMatchObject({ key: "roster", revision: 2, value: [{ personId: 1, group: "B", active: false }, { personId: 3, group: "D", active: true }] });
  await waitFor(() => expect(screen.queryByRole("button", { name: "Apply" })).toBeNull());
});

it("does not apply a removed bulk roster group and Keep current uses the latest rows", async () => {
  const { docs, writes, initial } = fixture("roster");
  await click("Bulk Select");
  await click("Select all filtered");
  await click("Bulk edit");
  await click("Group code, Keep current");
  await click("D");
  docs.roster = { revision: 2, value: [{ ...initial.roster[0], group: "B" }, initial.roster[1]] };
  docs.groups = { revision: 2, value: groups("B", "C") };
  await loadConfig();
  await click("Apply");
  expect((await screen.findByRole("alert")).textContent).toContain("Group “D” no longer exists");
  expect(writes).toHaveLength(0);
  await click("Group code, D");
  await click("Keep current");
  await click("Apply");
  expect(writes[0]).toMatchObject({ key: "roster", revision: 2, value: [{ personId: 1, group: "B" }, { personId: 2, group: "C" }] });
  await waitFor(() => expect(screen.queryByRole("button", { name: "Apply" })).toBeNull());
});

it("does not recreate a deleted single roster target", async () => {
  const { docs, writes, initial } = fixture("roster");
  await fireEvent.click(screen.getByText("Avery"));
  docs.roster = { revision: 2, value: [initial.roster[1]] };
  await loadConfig();
  await click("Save");
  expect(await screen.findByText("This person was deleted.")).toBeTruthy();
  expect(writes).toHaveLength(0);
});

it("reviews a conflicting profile list after 409 and preserves unrelated draft edits", async () => {
  const { docs, writes, initial } = fixture("profiles");
  await fireEvent.click(screen.getByText("Class"));
  await input("Description", "Edited here");
  await click("Add included subgroups");
  const searchBox = () => screen.getByRole("textbox", { name: "Add included subgroups" });
  await fireEvent.keyDown(searchBox(), { key: "Escape" });
  expect(document.activeElement).toBe(button("Add included subgroups"));
  expect(button("Save")).toBeTruthy();
  await click("Add included subgroups");
  await fireEvent.input(searchBox(), { target: { value: "NEW*" } });
  await click("Add “NEW*”");
  docs.groups = { revision: 2, value: groups("B", "C", "D") };
  docs.profiles = { revision: 2, value: [initial.profiles[1], { ...initial.profiles[0], name: "Renamed profile", includedSubgroups: ["B", "B", "A*"], active: false }] };
  await click("Save");
  expect(await screen.findByText("Your submitted list")).toBeTruthy();
  await saveReady("Save");
  await click("Save");
  expect(screen.getByText(/^A\s*, A, A\*, NEW\*$/, { selector: "dd" })).toBeTruthy();
  expect(writes.map((write) => write.revision)).toEqual([1]);
  await click("Confirm reviewed list");
  await click("Save");
  expect(writes.map((write) => write.revision)).toEqual([1, 2]);
  expect(writes[1].value[0]).toEqual(initial.profiles[1]);
  expect(writes[1].value[1]).toMatchObject({
    id: "p1", name: "Renamed profile", description: "Edited here", active: false, includedSubgroups: ["B", "B", "A*"],
    groupSortOrder: [" old, code ", " old, code "], meetingIds: ["001"],
  });
  await waitFor(() => expect(screen.queryByRole("button", { name: "Save" })).toBeNull());
});

it("clears picked-code metadata when conflict review replaces chips sharing the same token", async () => {
  const { docs, writes, initial } = fixture("profiles");
  const withOrder = (groupSortOrder: string[]) => [{ ...initial.profiles[0], groupSortOrder }, initial.profiles[1]];
  docs.profiles = { revision: 2, value: withOrder(["A"]) };
  await loadConfig();
  await fireEvent.click(screen.getByText("Class"));
  await input("Description", "Keep my edit");
  await click("Add group sort order");
  await click("D");

  docs.profiles = { revision: 3, value: withOrder(["A", "C", "D"]) };
  await loadConfig();
  await click("Save");
  expect(writes).toHaveLength(0);
  await click("Confirm reviewed list");
  await click("Move D up");
  await click("Move D down");

  docs.groups = { revision: 2, value: groups("A", "C", "E") };
  docs.profiles = { revision: 4, value: withOrder(["A", "C", "E"]) };
  await loadConfig();
  await click("Save");
  expect(writes[0]).toMatchObject({ revision: 4, value: [{ description: "Keep my edit", groupSortOrder: ["A", "C", "E"] }, {}] });
});

it.each(["remove", "reorder"])("does not merge a profile %s with a concurrent rename", async (operation) => {
  const { docs, writes, initial } = fixture("profiles");
  const list = operation === "remove" ? "includedSubgroups" : "groupSortOrder";
  const other = list === "includedSubgroups" ? "groupSortOrder" : "includedSubgroups";
  const edited = { ...initial.profiles[0], [list]: ["A", "B"], [other]: ["B"] };
  docs.profiles = { revision: 2, value: [edited, initial.profiles[1]] };
  docs.groups = { revision: 2, value: groups("A", "B", "D") };
  await loadConfig();
  await fireEvent.click(screen.getByText("Class"));
  await input("Description", "Keep my edit");
  await click(operation === "remove" ? "Remove A" : "Move B up");
  await click(operation === "remove" ? "Add group sort order" : "Add included subgroups");
  await click("D");
  docs.groups = { revision: 3, value: groups("C", "B", "D") };
  docs.profiles = { revision: 3, value: [{ ...edited, [list]: ["C", "B"] }, initial.profiles[1]] };
  await loadConfig();

  await click("Save");
  expect(await screen.findByText("Your submitted list")).toBeTruthy();
  expect(screen.getByText(operation === "remove" ? "B" : "B, A", { selector: "dd" })).toBeTruthy();
  expect(button("Remove C")).toBeTruthy();
  expect(screen.getByLabelText<HTMLTextAreaElement>("Description").value).toBe("Keep my edit");
  await click("Save");
  expect(writes).toHaveLength(0);
  if (operation === "remove") await click("Remove C");
  else await click("Move B up");
  await click("Confirm reviewed list");
  await click("Save");
  expect(writes[0]).toMatchObject({ revision: 3, value: [{ description: "Keep my edit", [list]: operation === "remove" ? ["B"] : ["B", "C"], [other]: ["B", "D"] }, {}] });
});

it.each(["single", "open bulk", "selected bulk"])("blocks a recycled highest roster ID in the %s editor", async (editor) => {
  const { docs, writes, initial } = fixture("roster");
  if (editor === "single") {
    await fireEvent.click(screen.getByText("Blair"));
    await input("Canonical name *", "Edited Blair");
  } else {
    await click("Bulk Select");
    await click("Select all filtered");
    if (editor === "open bulk") await click("Bulk edit");
  }

  docs.roster = { revision: 2, value: [initial.roster[0]] };
  // The next add allocates the highest ID again, even when the new person shares the old name.
  const replacement = { ...person(2, "Blair", "C"), createdAt: "2026-12-02T12:00:00Z" };
  docs.roster = { revision: 3, value: [initial.roster[0], replacement] };
  await loadConfig();
  if (editor !== "single") {
    if (editor === "selected bulk") await click("Bulk edit");
    await click("Group code, Keep current");
    await click("D");
  }

  const submit = editor === "single" ? "Save" : "Apply";
  await click(submit);
  expect(await screen.findByText(editor === "single" ? /Reopen the roster entry/ : /Select the new entries again/, { selector: ".slide-panel .error" })).toBeTruthy();
  expect(writes).toHaveLength(0);
  await click(submit);
  if (editor !== "single") {
    expect(writes[0]).toMatchObject({ revision: 3, value: [{ personId: 1, group: "D" }, replacement] });
  } else {
    expect(writes).toHaveLength(0);
    expect(screen.getByLabelText<HTMLInputElement>("Canonical name *").value).toBe("Edited Blair");
  }
  expect(docs.roster.value[1]).toEqual(replacement);
});

it("requires a removed profile selection to be replaced after refresh before the first Save", async () => {
  const { docs, writes, initial } = fixture("profiles");
  await fireEvent.click(screen.getByText("Class"));
  await click("Add group sort order");
  await click("D");
  docs.groups = { revision: 2, value: groups("B", "C") };
  docs.profiles = { revision: 2, value: [{ ...initial.profiles[0], includedSubgroups: ["B", "B", "A*"] }, initial.profiles[1]] };
  await loadConfig();
  await click("Save");
  expect(await screen.findByText(/Group “D” no longer exists/)).toBeTruthy();
  expect(writes).toHaveLength(0);
  await click("Remove D");
  await click("Add group sort order");
  await click("C");
  await click("Save");
  expect(writes[0]).toMatchObject({ revision: 2, value: [{ includedSubgroups: ["B", "B", "A*"], groupSortOrder: [" old, code ", " old, code ", "C"] }, {}] });
  await waitFor(() => expect(screen.queryByRole("button", { name: "Save" })).toBeNull());
});

it("blocks a deleted profile and rebases a bulk threshold edit onto the latest surviving selection", async () => {
  const { docs, writes, initial } = fixture("profiles");
  await fireEvent.click(screen.getByText("Office"));
  docs.profiles = { revision: 2, value: [initial.profiles[0]] };
  await loadConfig();
  await click("Save");
  expect(await screen.findByText("This attendance profile was deleted.")).toBeTruthy();
  expect(writes).toHaveLength(0);
  await click("Cancel");
  await click("Bulk Select");
  await fireEvent.click(screen.getByRole("checkbox"));
  await input("Late min", "15");
  docs.profiles = { revision: 3, value: [{ ...initial.profiles[0], includedSubgroups: ["B", "A*"], active: false, returnWindowMinutes: 12 }] };
  docs.groups = { revision: 3, value: groups("B", "C") };
  await click("Apply bulk edit");
  await screen.findByRole("alert");
  await saveReady("Apply bulk edit");
  await click("Apply bulk edit");
  expect(writes.map((write) => write.revision)).toEqual([2, 3]);
  expect(writes[1].value[0]).toMatchObject({ id: "p1", includedSubgroups: ["B", "A*"], active: false, lateAfterMinutes: 15, returnWindowMinutes: 12 });
  await saveReady("Apply bulk edit");
});
