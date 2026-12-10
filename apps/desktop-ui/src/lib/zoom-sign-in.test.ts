// @vitest-environment happy-dom
import { get } from "svelte/store";
import { afterEach, expect, it, vi } from "vitest";
import { zoomSignIn } from "./api";
import { setUiLanguage, uiLanguage } from "./i18n-core";
import { toast } from "./toast";

afterEach(() => {
  vi.unstubAllGlobals();
  toast.clear();
});

it.each([
  ["en", "Web sign-in needs port 47812. Sign in from the desktop app"],
  ["zh-CN", "网页登录需要端口 47812。请在桌面应用中登录"],
] as const)("explains the web sign-in port requirement in %s", async (language, message) => {
  const previousLanguage = get(uiLanguage);
  try {
    setUiLanguage(language);
    vi.stubGlobal("fetch", vi.fn(async () => new Response(
      JSON.stringify({ error: "web_sign_in_needs_port_47812" }), { status: 409 },
    )));
    await zoomSignIn();
    expect(get(toast)).toEqual([expect.objectContaining({
      type: "error",
      message: expect.stringContaining(message),
    })]);
  } finally {
    setUiLanguage(previousLanguage);
  }
});
