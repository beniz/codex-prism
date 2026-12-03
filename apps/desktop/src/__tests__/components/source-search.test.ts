import { afterEach, beforeAll, afterAll, expect, it, vi } from "vitest";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { history, undo } from "@codemirror/commands";
import { search, searchPanelOpen } from "@codemirror/search";
import {
  createSourceSearchPanel,
  openSourceSearch,
} from "@/components/workspace/editor/search-panel";
import { useAgentChatStore } from "@/stores/agent-chat-store";

// jsdom has no layout implementation for CodeMirror's scheduled measurements.
beforeAll(() => {
  Object.defineProperties(Range.prototype, {
    getClientRects: { configurable: true, value: () => [] },
    getBoundingClientRect: { configurable: true, value: () => new DOMRect() },
  });
});
afterAll(() => {
  Reflect.deleteProperty(Range.prototype, "getClientRects");
  Reflect.deleteProperty(Range.prototype, "getBoundingClientRect");
});
let view: EditorView;
function setup(doc: string) {
  view = new EditorView({
    parent: document.body,
    state: EditorState.create({
      doc,
      extensions: [
        history(),
        search({
          literal: true,
          createPanel: (v) => createSourceSearchPanel(v, () => {}),
        }),
      ],
    }),
  });
  openSourceSearch(view, true);
}
function input(label: string, value: string) {
  const el = view.dom.querySelector<HTMLInputElement>(
    `input[aria-label="${label}"]`,
  )!;
  el.value = value;
  el.dispatchEvent(new Event("input", { bubbles: true }));
  return el;
}
function button(label: string) {
  return Array.from(view.dom.querySelectorAll("button")).find(
    (el) => el.textContent === label,
  )!;
}
afterEach(() => {
  view.destroy();
  useAgentChatStore.setState({ locked: false });
});
it("replaces literal TeX throughout the file in one undoable edit", () => {
  setup(String.raw`\newcommand \newcommand`);
  expect(button("Replace…").title).toBe("Replace (Ctrl+Shift+F)");
  input("Find", String.raw`\newcommand`);
  input("Replace with", String.raw`\renewcommand`);
  button("Replace all").click();
  expect(view.state.doc.toString()).toBe(
    String.raw`\renewcommand \renewcommand`,
  );
  undo(view);
  expect(view.state.doc.toString()).toBe(String.raw`\newcommand \newcommand`);
});
it("counts whole-word case-sensitive matches and allows find while locked", async () => {
  setup("mass Massive MASS massive mass");
  input("Find", "mass");
  button("Whole word").click();
  button("Match case").click();
  button("Next").click();
  button("Next").click();
  await vi.waitFor(() => expect(view.dom.textContent).toContain("2 of 2"));
  useAgentChatStore.setState({ locked: true });
  expect(button("Replace all").disabled).toBe(true);
  expect(button("Previous").disabled).toBe(false);
  useAgentChatStore.setState({ locked: false });
  button("Replace all").click();
  expect(view.state.doc.toString()).toBe(" Massive MASS massive ");
});
it("supports capture groups and blocks malformed regexes", () => {
  setup("eq12 eq4");
  button("Regex").click();
  const field = input("Find", "[");
  expect(button("Replace").disabled).toBe(true);
  expect(view.dom.textContent).toContain("Invalid regular expression");
  input("Find", String.raw`eq(\d+)`);
  input("Replace with", "($1)");
  button("Replace all").click();
  expect(view.state.doc.toString()).toBe("(12) (4)");
  field.focus();
  field.dispatchEvent(
    new KeyboardEvent("keydown", { key: "Escape", bubbles: true }),
  );
  expect(searchPanelOpen(view.state)).toBe(false);
  expect(view.hasFocus).toBe(true);
});
it("seeds Find from a single-line selection and reopens without moving it", () => {
  setup("one two two");
  button("Close").click();
  view.dispatch({ selection: { anchor: 4, head: 7 } });
  openSourceSearch(view);
  expect(view.dom.querySelector<HTMLInputElement>("[main-field]")?.value).toBe(
    "two",
  );
  button("Next").click();
  openSourceSearch(view);
  expect(view.state.selection.main.from).toBe(8);
  button("Next").click();
  expect(view.state.selection.main.from).toBe(4);
});
it("handles zero-width replacements and recounts after document changes", async () => {
  setup("a1 b2");
  button("Regex").click();
  input("Find", "(?=[0-9])");
  input("Replace with", "#");
  button("Replace all").click();
  expect(view.state.doc.toString()).toBe("a#1 b#2");
  view.dispatch({
    changes: { from: 0, to: view.state.doc.length, insert: "x3" },
  });
  await vi.waitFor(() => expect(view.dom.textContent).toContain("1 match"));
});
