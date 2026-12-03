import { syntaxTree, syntaxTreeAvailable } from "@codemirror/language";
import type { Diagnostic } from "@codemirror/lint";
import type { EditorView } from "@codemirror/view";
import { latexLinter } from "codemirror-lang-latex";
import {
  resolveTexRoot,
  stripTexComments,
  type TexSourceFile,
} from "./latex-project";

const documentLinter = latexLinter();
const fragmentLinter = latexLinter({ checkMissingDocumentEnv: false });

const verbatimEnvironments = new Set([
  "verbatim",
  "verbatim*",
  "Verbatim",
  "Verbatim*",
  "boxedverbatim",
  "lstlisting",
  "minted",
  "tcblisting",
  "codeexample",
  "comment",
]);

// Skip comments, inline examples and escaped control symbols as whole tokens.
// The remaining captures keep their offsets in the original editor buffer.
const environmentTokens = [
  /%[^\n]*/,
  /\\lstinline(?:\[[^\]\n]*\])?\{(?:[^{}\n]|\{[^{}\n]*\})*\}/,
  /\\(?:verb\*?|lstinline(?:\[[^\]\n]*\])?)(?<delimiter>[^\sA-Za-z])[^\n]*?\k<delimiter>/,
  /\\(?<command>begin|end)(?:\s|%[^\n]*\n)*\{(?<name>[\w@*+.-]+)\}/,
  /\\[^A-Za-z]/,
]
  .map((pattern) => pattern.source)
  .join("|");

// Grammar recovery can omit a closing command or parse example code as LaTeX.
// Verify only environment diagnostics the parser actually raised.
function verifyEnvironmentDiagnostics(
  diagnostics: Diagnostic[],
  source: string,
) {
  type Range = Pick<Diagnostic, "from" | "to">;
  const missing = new Map<string, Range[]>();
  for (const { message } of diagnostics) {
    const match = /^Missing \\(?:begin|end)\{([\w@*+.-]+)\}$/.exec(message);
    if (match) {
      missing.set(`Missing \\begin{${match[1]}}`, []);
      missing.set(`Missing \\end{${match[1]}}`, []);
    }
  }
  if (!missing.size) return diagnostics;

  const tokens = new RegExp(environmentTokens, "g");
  let inDocument = false;
  for (let token = tokens.exec(source); token; token = tokens.exec(source)) {
    const { command, name } = token.groups!;
    if (!command) continue;
    const pending = missing.get(`Missing \\end{${name}}`);
    if (pending) {
      const range = { from: token.index, to: tokens.lastIndex };
      if (command === "begin") pending.push(range);
      else if (!pending.pop())
        missing.get(`Missing \\begin{${name}}`)?.push(range);
    }
    if (name === "document") {
      if (command === "end" && inDocument) break;
      if (command === "begin") inDocument = true;
    }
    if (command === "begin" && verbatimEnvironments.has(name)) {
      const end = source.indexOf(`\\end{${name}}`, tokens.lastIndex);
      if (end < 0) break;
      tokens.lastIndex = end;
    }
  }
  return diagnostics.flatMap((diagnostic) => {
    const ranges = missing.get(diagnostic.message);
    if (!ranges) return [diagnostic];
    const range = ranges.pop();
    return range ? [{ ...diagnostic, ...range }] : [];
  });
}

export function lintProjectLatex(
  view: EditorView,
  fileId: string,
  files: readonly TexSourceFile[],
) {
  // The parse context can finish before the completed tree is published to the
  // editor state. The upstream linter reads that published tree, not the context.
  if (
    !syntaxTreeAvailable(view.state, view.state.doc.length) ||
    syntaxTree(view.state).length < view.state.doc.length
  )
    return [];
  const isRoot = resolveTexRoot(fileId, files) === fileId;
  // A literal document wrapper is authoritative even when grammar recovery
  // fails to represent it as a DocumentEnvironment node (e.g. complex macros).
  const source = view.state.doc.toString();
  const hasDocument = [
    ...stripTexComments(source).matchAll(/\\\\|\\begin\s*\{\s*document\s*\}/g),
  ].some((match) => match[0] !== "\\\\");
  const lint = isRoot && !hasDocument ? documentLinter : fragmentLinter;
  return verifyEnvironmentDiagnostics(lint(view), source);
}
