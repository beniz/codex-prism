import { expect, it } from "vitest";
import { shortcutLabel } from "@/lib/shortcuts";
it.each([
  ["MacIntel", "Cmd"],
  ["Linux x86_64", "Ctrl"],
  ["Win32", "Ctrl"],
])("labels shortcuts for %s", (os, mod) => {
  expect(shortcutLabel("replace", os)).toBe(`${mod}+Shift+F`);
  expect(shortcutLabel("mathPreview", os)).toBe(`${mod}+Shift+M`);
  expect(shortcutLabel("capture", os)).toBe(`${mod}+Shift+X`);
  expect(shortcutLabel("compile", os)).toBe(`${mod}+Enter`);
  expect(shortcutLabel("pdfFind", os)).toBe(`${mod}+F / ${mod}+S`);
  expect(shortcutLabel("chatFontSize", os)).toBe(`${mod}++ / ${mod}+-`);
  expect(shortcutLabel("mode", os)).toBe("Shift+Tab");
});
