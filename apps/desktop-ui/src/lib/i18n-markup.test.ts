import { describe, expect, it } from "vitest";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

const componentDir = join(process.cwd(), "src");
const pagesDir = join(componentDir, "pages");
const commonDir = join(componentDir, "lib", "common");
const pageFiles: string[] = [];
function collectPageFiles(directory: string) {
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    const file = join(directory, entry.name);
    if (entry.isDirectory()) collectPageFiles(file);
    else if (entry.name.endsWith(".svelte")) pageFiles.push(file);
  }
}
collectPageFiles(pagesDir);
collectPageFiles(commonDir);
const files = [
  join(componentDir, "App.svelte"),
  ...readdirSync(join(componentDir, "lib"))
    .filter((name) => name.endsWith(".svelte"))
    .map((name) => join(componentDir, "lib", name)),
  ...pageFiles,
];
const allowed =
  /^(AttendFlow|AttendFlow Desktop|Zoom|CSV|JSON|ID|English|简体中文|DESKTOP|Zoom Companion|[↑↓×◉⌘⚙▤⇄A])$/;

/**
 * Returns the Svelte markup of a component with its `<script>` and `<style>` blocks cut out,
 * so only template text is checked. Blocks are located by position (case-insensitive) rather
 * than removed with a regex replace; an unclosed block drops the rest of the file.
 */
function markupWithoutCodeBlocks(source: string): string {
  const lower = source.toLowerCase();
  let markup = "";
  let position = 0;
  while (position < source.length) {
    const nextScript = lower.indexOf("<script", position);
    const nextStyle = lower.indexOf("<style", position);
    const candidates = [nextScript, nextStyle].filter((index) => index >= 0);
    if (candidates.length === 0) {
      markup += source.slice(position);
      break;
    }
    const start = Math.min(...candidates);
    const closingTag = start === nextScript ? "</script>" : "</style>";
    markup += source.slice(position, start);
    const end = lower.indexOf(closingTag, start);
    if (end < 0) break;
    position = end + closingTag.length;
  }
  return markup;
}

describe("markupWithoutCodeBlocks", () => {
  it("removes script and style blocks in any letter case and keeps the markup", () => {
    const source =
      '<script lang="ts">let a = "<b>x</b>";</script><p>Hi</p><STYLE>p{}</STYLE><Script>1</SCRIPT><i>end</i>';
    expect(markupWithoutCodeBlocks(source)).toBe("<p>Hi</p><i>end</i>");
  });

  it("drops everything after an unclosed block", () => {
    expect(markupWithoutCodeBlocks("<p>a</p><style>p{}")).toBe("<p>a</p>");
  });
});

describe("Svelte markup localization", () => {
  it("keeps English text nodes out of markup unless explicitly allow-listed", () => {
    const findings: string[] = [];
    for (const file of files) {
      const source = markupWithoutCodeBlocks(readFileSync(file, "utf8"));
      for (const match of source.matchAll(
        />(([A-Za-z][A-Za-z0-9 #&·,.-]{2,}))</g,
      )) {
        const text = match[1].replace(/\s+/g, " ").trim();
        if (!text || allowed.test(text) || !/[A-Za-z]{3}/.test(text)) continue;
        findings.push(`${file}: ${text}`);
      }
    }
    expect(findings, findings.join("\n")).toEqual([]);
  });
});
