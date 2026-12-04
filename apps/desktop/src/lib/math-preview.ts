import "katex/dist/katex.min.css";

import { completionStatus } from "@codemirror/autocomplete";
import { syntaxTree, syntaxTreeAvailable } from "@codemirror/language";
import type { EditorState } from "@codemirror/state";
import {
  closeHoverTooltips,
  hoverTooltip,
  type EditorView,
  repositionTooltips,
} from "@codemirror/view";

const environments = new Set(["equation", "align", "gather", "multline"]);

export function hoveredFormula(state: EditorState, pos: number, side: -1 | 1) {
  if (!syntaxTreeAvailable(state, pos)) return null;
  let node = syntaxTree(state).resolveInner(pos, side);
  for (;;) {
    if (
      /Comment|Verbatim|VerbContent|LstInlineContent|LiteralArgContent/.test(
        node.name,
      )
    )
      return null;
    const { from, to } = node;
    if (
      [
        "DollarMath",
        "ParenMath",
        "BracketMath",
        "EquationEnvironment",
        "EquationArrayEnvironment",
      ].includes(node.name)
    ) {
      if (to - from > 8192 || !node.lastChild || node.lastChild.type.isError)
        return null;
      const text = state.sliceDoc(from, to);
      if (node.name.endsWith("Environment")) {
        const name = /^\\begin\s*\{([a-z]+)(\*?)\}/.exec(text);
        if (name && environments.has(name[1])) {
          const end = /\\end\s*\{([a-z]+)(\*?)\}$/.exec(text);
          if (!end || end[1] !== name[1] || end[2] !== name[2]) return null;
          const body = text.slice(name[0].length, end.index);
          // Local previews have no document counters. Starred AMS environments preserve explicit tags.
          return {
            from,
            to,
            display: true,
            tex: `\\begin{${name[1]}*}${body}\\end{${name[1]}*}`,
          };
        }
      } else {
        const delimiter =
          node.name === "DollarMath"
            ? node.getChild("DisplayMath")
              ? "$$"
              : "$"
            : node.name === "ParenMath"
              ? "\\("
              : "\\[";
        const closing =
          delimiter === "\\(" ? "\\)" : delimiter === "\\[" ? "\\]" : delimiter;
        if (!text.startsWith(delimiter) || !text.endsWith(closing)) return null;
        return {
          from,
          to,
          display: delimiter === "$$" || delimiter === "\\[",
          tex: text.slice(delimiter.length, -closing.length),
        };
      }
    }
    if (!node.parent) return null;
    node = node.parent;
  }
}

export function createMathPreview(
  view: EditorView,
  tex: string,
  displayMode: boolean,
) {
  const dom = document.createElement("div");
  dom.className = "math-hover-preview";
  dom.setAttribute("role", "tooltip");
  dom.setAttribute("aria-label", "Math preview");
  let active = true;
  const dismiss = (event: KeyboardEvent) => {
    if (event.key === "Escape") view.dispatch({ effects: closeHoverTooltips });
  };
  return {
    dom,
    mount() {
      dom.ownerDocument.addEventListener("keydown", dismiss, true);
      void import("katex")
        .then(({ default: renderer }) => {
          if (active)
            renderer.render(tex, dom, {
              displayMode,
              // Labels identify the equation in the document and have no visible output.
              macros: { "\\label": { numArgs: 1, tokens: [] } },
              trust: false,
              throwOnError: true,
              maxSize: 20,
            });
        })
        .catch(() => {
          if (active)
            dom.textContent =
              "Preview unavailable for this formula. See the compiled PDF.";
        })
        .finally(() => {
          if (active) repositionTooltips(view);
        });
    },
    destroy() {
      active = false;
      dom.ownerDocument.removeEventListener("keydown", dismiss, true);
    },
  };
}

export const mathPreviewExtension = hoverTooltip(
  (view, pos, side) => {
    if (!view.state.selection.main.empty || completionStatus(view.state))
      return null;
    const formula = hoveredFormula(view.state, pos, side);
    if (!formula || !formula.tex.trim()) return null;
    return {
      pos: formula.from,
      end: formula.to,
      above: true,
      create: () => createMathPreview(view, formula.tex, formula.display),
    };
  },
  {
    hoverTime: 500,
    hideOnChange: true,
    hideOn: (tr) => !!completionStatus(tr.state),
  },
);
