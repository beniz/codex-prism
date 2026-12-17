// Use CodeMirror's Mod notation so source-editor bindings can use these keys directly.
const groups = [
  "Application",
  "Projects and templates",
  "Source editor",
  "PDF",
  "Chat",
] as const;
type Group = (typeof groups)[number];
type Shortcut = { group: Group; action: string; key: string; context?: string };
export const shortcuts = {
  newWindow: {
    group: "Application",
    action: "Open a new window",
    key: "Mod-Shift-n",
  },
  debug: {
    group: "Application",
    action: "Toggle debug panel",
    key: "Mod-Shift-d",
  },
  togglePdf: {
    group: "Application",
    action: "Toggle PDF pane",
    key: "Mod-\\",
    context: "In a project",
  },
  deleteFile: {
    group: "Application",
    action: "Request deletion of selected files or folders",
    key: "Delete / Backspace",
    context:
      "In a project, outside text inputs. Uses the active file if nothing is selected.",
  },
  librarySearch: {
    group: "Projects and templates",
    action: "Focus search",
    key: "Mod-k",
  },
  find: { group: "Source editor", action: "Find in file", key: "Mod-f" },
  replace: {
    group: "Source editor",
    action: "Find and replace",
    key: "Mod-Shift-f",
  },
  next: {
    group: "Source editor",
    action: "Next / previous match",
    key: "Enter / Shift-Enter",
    context: "In the Find field",
  },
  replaceMatch: {
    group: "Source editor",
    action: "Replace current match",
    key: "Enter",
    context: "In the replacement field",
  },
  closeSearch: {
    group: "Source editor",
    action: "Close search",
    key: "Escape",
  },
  mathPreview: {
    group: "Source editor",
    action: "Toggle math previews on hover",
    key: "Mod-Shift-m",
    context: "With a LaTeX source file focused",
  },
  compile: {
    group: "Source editor",
    action: "Compile document",
    key: "Mod-Enter",
  },
  save: { group: "Source editor", action: "Save current file", key: "Mod-s" },
  bold: { group: "Source editor", action: "Bold", key: "Mod-b" },
  italic: { group: "Source editor", action: "Italic", key: "Mod-i" },
  comment: { group: "Source editor", action: "Toggle comment", key: "Mod-/" },
  completion: {
    group: "Source editor",
    action: "Accept completion",
    key: "Tab",
    context: "With a suggestion selected",
  },
  indent: {
    group: "Source editor",
    action: "Indent / outdent",
    key: "Tab / Shift-Tab",
  },
  keep: {
    group: "Source editor",
    action: "Keep all changes",
    key: "Mod-y",
    context: "In an inline merge",
  },
  discard: {
    group: "Source editor",
    action: "Undo all changes",
    key: "Mod-n",
    context: "In an inline merge",
  },
  pdfFind: {
    group: "PDF",
    action: "Find in PDF",
    key: "Mod-f / Mod-s",
    context: "With the PDF focused",
  },
  pdfMatch: {
    group: "PDF",
    action: "Next / previous match",
    key: "Enter / Shift-Enter",
    context: "In PDF search",
  },
  goToPage: {
    group: "PDF",
    action: "Go to a page",
    key: "Enter",
    context: "After entering a page number in the PDF toolbar",
  },
  pdfZoom: {
    group: "PDF",
    action: "Zoom in / out / reset",
    key: "Mod-= / Mod-- / Mod-0",
    context: "With the PDF focused",
  },
  capture: { group: "PDF", action: "Toggle Capture & Ask", key: "Mod-Shift-x" },
  escapePdf: {
    group: "PDF",
    action: "Close search, cancel capture, or exit paper view",
    key: "Escape",
  },
  chatFontSize: {
    group: "Chat",
    action: "Increase / decrease chat font size",
    key: "Mod-+ / Mod--",
    context: "With the chat focused",
  },
  send: { group: "Chat", action: "Send message", key: "Enter" },
  newline: { group: "Chat", action: "Insert a new line", key: "Shift-Enter" },
  mode: {
    group: "Chat",
    action: "Toggle Plan mode",
    key: "Shift-Tab",
    context: "In an idle composer",
  },
  history: {
    group: "Chat",
    action: "Recall previous / next prompt",
    key: "↑ / ↓",
    context: "Start with ↑ in an empty composer",
  },
  mentions: {
    group: "Chat",
    action: "Open or accept source completion",
    key: "Tab",
    context: "At an @ reference",
  },
  choose: {
    group: "Chat",
    action: "Select a suggestion",
    key: "↑ / ↓",
    context: "In source completion",
  },
  accept: {
    group: "Chat",
    action: "Accept / dismiss suggestion",
    key: "Enter / Escape",
    context: "In source completion",
  },
} as const satisfies Record<string, Shortcut>;

export function shortcutLabel(
  id: keyof typeof shortcuts,
  platform = navigator.platform,
) {
  return shortcuts[id].key
    .split(" / ")
    .map((chord) =>
      chord
        .replace(/-([a-z])$/, (_, letter: string) => "-" + letter.toUpperCase())
        .replace(/^Mod-/, /Mac/i.test(platform) ? "Cmd+" : "Ctrl+")
        .replace("Shift-", "Shift+"),
    )
    .join(" / ");
}

export const shortcutGroups = groups.map((group) => ({
  group,
  entries: (Object.keys(shortcuts) as (keyof typeof shortcuts)[]).filter(
    (id) => shortcuts[id].group === group,
  ),
}));
