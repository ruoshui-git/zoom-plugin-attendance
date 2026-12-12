// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import MeetingProfileWorkspace from "./MeetingProfileWorkspace.svelte";
import ConfirmDialog from "./common/ConfirmDialog.svelte";

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

describe("attendance profile workspace", () => {
  it("shows required name validation and locks the default profile name", async () => {
    render(ConfirmDialog);
    render(MeetingProfileWorkspace, {
      profiles: [
        {
          id: "default-all",
          name: "All participants",
          includedSubgroups: [],
          lateAfterMinutes: 10,
          returnWindowMinutes: 8,
          active: true,
        },
      ],
      language: "en",
    });
    await fireEvent.click(screen.getByText("＋ Add Profile"));
    const name = screen.getByLabelText("Name (required)") as HTMLInputElement;
    expect(name.disabled).toBe(false);
    await fireEvent.click(screen.getByText("Save"));
    expect(screen.getByText("Name is required")).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await fireEvent.click(screen.getByText("All participants"));
    expect(
      (screen.getByLabelText("Name (required)") as HTMLInputElement).disabled,
    ).toBe(true);
  });

  it("uses the shared confirmation dialog before deleting selected profiles", async () => {
    render(ConfirmDialog);
    render(MeetingProfileWorkspace, {
      profiles: [
        {
          id: "custom",
          name: "Custom",
          includedSubgroups: [],
          lateAfterMinutes: 10,
          returnWindowMinutes: 8,
          active: true,
        },
      ],
      language: "en",
    });
    await fireEvent.click(screen.getByText("Bulk Select"));
    const checkbox = screen.getAllByRole("checkbox")[0];
    await fireEvent.click(checkbox);
    await fireEvent.click(screen.getByText("Delete selected"));
    expect(
      await screen.findByText(
        "Delete selected profiles? The default profile is kept.",
      ),
    ).toBeTruthy();
    await fireEvent.click(screen.getByText("Cancel"));
    expect(screen.getByText("Custom")).toBeTruthy();
  });

  it("keeps legacy tokens byte-for-byte through chip selection, paste and sort changes", async () => {
    const fetchMock = vi.fn(async (_: string, request?: RequestInit) => ({
      ok: true,
      json: async () => ({ revision: 3, value: request?.method === "PUT" ? JSON.parse(String(request.body)).value : [] }),
    }));
    vi.stubGlobal("fetch", fetchMock);
    const { container } = render(MeetingProfileWorkspace, {
      groups: [{ code: "A", name: "Arts" }, { code: "a", name: "Other arts" }],
      profiles: [{
        id: "p", name: "School profile", includedSubgroups: [" legacy, old ", "  A**?  "],
        groupSortOrder: [" A ", "A*"], lateAfterMinutes: 10, returnWindowMinutes: 8, active: true,
      }],
    });
    await fireEvent.click(screen.getByText("School profile"));
    await fireEvent.click(screen.getByRole("button", { name: "Add included subgroups" }));
    await fireEvent.click(screen.getByRole("button", { name: "a — Other arts" }));
    await fireEvent.click(screen.getByRole("button", { name: "Add included subgroups" }));
    const input = screen.getByRole("textbox", { name: "Add included subgroups" });
    await fireEvent.paste(input, { clipboardData: { getData: () => "New-2,NEW**?[x]\nB" } });
    await fireEvent.click(screen.getByRole("button", { name: "Move A* up" }));
    const chips = container.querySelectorAll(".slide-panel fieldset:nth-of-type(2) li");
    expect(chips[0].textContent).toContain("A*");
    await fireEvent.dragStart(chips[0]);
    await fireEvent.drop(chips[1]);
    await fireEvent.click(screen.getByRole("button", { name: "Save" }));

    const write = fetchMock.mock.calls.find(([path, request]) => path === "/api/config/profiles" && request?.method === "PUT");
    expect(JSON.parse(String(write?.[1]?.body)).value[0]).toMatchObject({
      includedSubgroups: [" legacy, old ", "  A**?  ", "a", "New-2", "NEW**?[x]", "B"],
      groupSortOrder: [" A ", "A*"],
    });
    await waitFor(() => expect(screen.queryByLabelText("Name (required)")).toBeNull());
    expect(fetchMock).toHaveBeenCalledWith("/api/config/groups");
  });
});
