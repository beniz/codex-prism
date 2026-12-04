import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { describe, it, expect, vi } from "vitest";
import { scientificLatex } from "@/lib/syntax-theme";
import { createMathPreview, hoveredFormula } from "@/lib/math-preview";
function formula(text: string, pos: number, side: -1 | 1 = 1) {
  return hoveredFormula(
    EditorState.create({ doc: text, extensions: scientificLatex() }),
    pos,
    side,
  );
}
describe("LaTeX math under the pointer", () => {
  it.each([
    ["$x$", false],
    ["$$x$$", true],
    [String.raw`\(x\)`, false],
    [String.raw`\[x\]`, true],
  ] as const)("recognizes %s including its delimiters", (text, display) => {
    for (let i = 0; i < text.length; i++)
      expect(formula(text, i)).toEqual({
        from: 0,
        to: text.length,
        display,
        tex: "x",
      });
  });
  it.each([
    "align",
    "gather",
    "equation",
    "align*",
    "gather*",
    "equation*",
  ])("keeps the complete %s around a nested matrix", (name) => {
    const body = String.raw`x=\begin{matrix}1&2\end{matrix}\tag{A}`;
    const text = `\\begin{${name}}\n${body}\n\\end{${name}}`;
    const result = formula(text, text.indexOf("1&2"));
    expect(result?.tex).toContain(body);
    expect(result?.tex).toContain(`\\begin{${name.replace("*", "")}*}`);
    expect(result?.display).toBe(true);
  });
  it.each([
    "prose",
    "% $x$",
    String.raw`\$x`,
    String.raw`\verb|$x$|`,
    String.raw`\begin{lstlisting}$x$\end{lstlisting}`,
    "$x",
    "$$x$",
    String.raw`\begin{equation}x\end{align}`,
    "$a % x\n+b$",
    "$x" + "a".repeat(8192) + "$",
  ])("skips non-previewable input", (text) => {
    expect(formula(text, Math.max(0, text.indexOf("x")))).toBeNull();
  });
  it("uses the indicated side at an adjacent formula boundary", () => {
    expect(formula("$a$$b$", 3, -1)?.tex).toBe("a");
    expect(formula("$a$$b$", 3, 1)?.tex).toBe("b");
  });
});
it("renders a labeled equation hovered from its body and preserves its explicit tag", async () => {
  const source = String.raw`\begin{document}
\begin{equation}
  E = mc^2 \label{eq:energy}\tag{A}
\end{equation}
\end{document}`;
  const result = formula(source, source.indexOf("mc"));
  expect(result).toBeTruthy();
  const view = new EditorView();
  const preview = createMathPreview(view, result!.tex, result!.display);
  try {
    preview.mount();
    await vi.waitFor(() => {
      const rendered = preview.dom.querySelector(".katex-html");
      expect(rendered?.textContent).toContain("mc");
      expect(rendered?.querySelector(".tag")?.textContent).toContain("A");
      expect(rendered?.textContent).not.toContain("eq:energy");
    });
  } finally {
    preview.destroy();
    view.destroy();
  }
});
it("discards a pending render when the editor closes and reports unsupported math locally", async () => {
  const view = new EditorView();
  const stale = createMathPreview(view, "x", false);
  const unsupported = createMathPreview(
    view,
    String.raw`\unknownProjectMacro{x}`,
    true,
  );
  try {
    stale.mount();
    stale.destroy();
    unsupported.mount();
    await vi.waitFor(() =>
      expect(unsupported.dom.textContent).toContain("See the compiled PDF"),
    );
    expect(stale.dom.childNodes.length).toBe(0);
  } finally {
    unsupported.destroy();
    view.destroy();
  }
});
