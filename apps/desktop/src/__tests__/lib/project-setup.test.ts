import { expect, it } from "vitest";
import { mergeSetup, type SetupDraft } from "@/lib/project-setup";

function blank(): SetupDraft {
  return {
    projectName: "",
    parentDirectory: null,
    firstTask: "",
    files: [],
    settings: { revision: 0, instructions: "", sources: [], connections: [] },
  };
}
const reply = {
  reply: "Prepared",
  projectName: null,
  parentDirectory: null,
  firstTask: null,
  instructions: null,
  addSources: [],
  removeSourceIds: [],
  removeFiles: [],
};

it("registers supplied locations structurally, keeps files as pending imports, and deduplicates follow-ups", () => {
  const sources = [
    { kind: "directory", path: "C:\\Data with spaces", host: null },
    { kind: "file", path: "/work/reference.pdf", host: null },
    { kind: "remoteDirectory", host: "lab", path: "/data" },
    { kind: "http", path: "https://example.org/paper#results", host: null },
    { kind: "serviceApi", path: "http://localhost:3000/api", host: null },
  ] as const;
  const response = {
    ...reply,
    addSources: sources.map((s) => ({ ...s, name: s.path, replacesId: null })),
  };
  const text = sources
    .map((s) => (s.host ? `${s.host}:${s.path}` : s.path))
    .join(" ");
  const { draft } = mergeSetup(blank(), blank(), response, [text]);
  expect(draft.settings.sources.map((s) => s.kind)).toEqual([
    "directory",
    "remoteDirectory",
    "http",
    "serviceApi",
  ]);
  expect(draft.files).toEqual(["/work/reference.pdf"]);
  expect(draft.settings.connections?.map((c) => c.host)).toEqual(["lab"]);
  expect(mergeSetup(draft, draft, response, [text]).draft).toEqual(draft);
});

it("keeps newer manual field edits and a source edited or removed during the turn", () => {
  const base = blank();
  base.files = ["/reference"];
  const original = {
    id: "url",
    kind: "http" as const,
    path: "https://example.org",
    name: "Original",
  };
  base.settings.sources.push(original);
  const current = structuredClone(base);
  current.projectName = "Manual";
  current.settings.sources[0].name = "Edited";
  current.files = ["/new"];
  const result = mergeSetup(
    base,
    current,
    {
      ...reply,
      projectName: "Suggested",
      firstTask: "Draft slides.",
      addSources: [
        {
          kind: "file",
          path: "/reference",
          name: "Reference",
          host: null,
          replacesId: null,
        },
        {
          kind: "http",
          path: "https://new.example.org",
          name: "Replacement",
          host: null,
          replacesId: "url",
        },
      ],
    },
    ["Change the URL to https://new.example.org"],
  );
  expect(result.draft.projectName).toBe("Manual");
  expect(result.draft.firstTask).toBe("Draft slides.");
  expect(result.draft.files).toEqual(["/new"]);
  expect(result.draft.settings.sources).toEqual(current.settings.sources);
  expect(result.reply).toContain("Kept your edits");
});

it("asks for unsupplied locations without probing a guessed parent", () => {
  const { draft, reply: message } = mergeSetup(
    blank(),
    blank(),
    {
      ...reply,
      parentDirectory: "/data",
      addSources: [
        {
          kind: "directory",
          name: "Guessed",
          path: "/other",
          host: null,
          replacesId: null,
        },
      ],
    },
    ["Read /data/sub/report.pdf"],
  );
  expect(draft.parentDirectory).toBeNull();
  expect(draft.settings.sources).toEqual([]);
  expect(message).toContain("Please supply");
});
