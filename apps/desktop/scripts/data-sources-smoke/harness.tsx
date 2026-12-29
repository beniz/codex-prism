import { useState } from "react";
import { DataSourceEditor } from "../../src/components/data-source-editor";
import { saveSourcesWithFiles } from "../../src/lib/data-sources";
import { createRoot } from "react-dom/client";
import "../../src/styles/globals.css";
import type { ProjectSettings } from "../../src/lib/data-sources";
let settings: ProjectSettings = { revision: 0, instructions: "", sources: [] };
(window as any).__TAURI_INTERNALS__ = {
  invoke: async (command: string, args: any) => {
    if (command === "plugin:dialog|open")
      return args.options?.directory
        ? ["/local/research"]
        : ["/external/paper.txt"];
    if (command !== "project_service") return [];
    if (args.operation === "settings_get") return structuredClone(settings);
    if (args.operation === "settings_set") {
      settings = {
        ...args.args,
        sources: [
          ...args.args.sources,
          ...(args.args.pendingImports ?? []).map((f: any) => ({
            id: crypto.randomUUID(),
            name: "paper.txt",
            kind: "file",
            path: f.destination,
          })),
        ],
        pendingImports: [],
        revision: settings.revision + 1,
      };
      return structuredClone(settings);
    }
    if (args.operation === "url_source_test")
      return {
        status: 200,
        title: "Model guide",
        excerpt: "2.3 Model Training",
      };
    if (args.operation === "source_test") return { reachable: true };
    if (args.operation === "sources_status")
      return settings.sources.map((s) => ({
        id: s.id,
        reachable: true,
        error: null,
      }));
    throw new Error(`Unexpected operation ${args.operation}`);
  },
};
const { ProjectInstructions } = await import(
  "../../src/components/agent-chat/project-instructions"
);
const { DataSources } = await import("../../src/components/data-sources");
function Harness() {
  const [created, setCreated] = useState(false);
  const [draft, setDraft] = useState<ProjectSettings>({
    revision: 0,
    instructions: "",
    sources: [],
  });
  const [files, setFiles] = useState<string[]>([]);
  return created ? (
    <main className="w-80">
      <ProjectInstructions projectId="fixture" projectName="Research" />
      <DataSources projectId="fixture" />
    </main>
  ) : (
    <main>
      <DataSourceEditor
        settings={draft}
        setSettings={setDraft}
        files={files}
        setFiles={setFiles}
      />
      <button
        onClick={() =>
          void saveSourcesWithFiles("fixture", "/project", draft, files).then(
            () => setCreated(true),
          )
        }
      >
        Create project
      </button>
    </main>
  );
}
createRoot(document.getElementById("root")!).render(<Harness />);
const pause = () => new Promise((resolve) => setTimeout(resolve, 100));
async function waitFor(test: () => boolean) {
  for (let n = 0; n < 100; n++) {
    if (test()) return;
    await pause();
  }
  throw new Error("UI condition timed out");
}
async function click(label: string) {
  await waitFor(() => {
    try {
      return !button(label).disabled;
    } catch {
      return false;
    }
  });
  button(label).click();
  await pause();
}
function button(label: string) {
  const b = [...document.querySelectorAll("button")].find(
    (b) => b.textContent === label,
  );
  if (!b) throw new Error(`Missing button: ${label}`);
  return b;
}
async function edit(label: string, value: string) {
  await waitFor(() => !!document.querySelector(`input[aria-label="${label}"]`));
  const input = document.querySelector<HTMLInputElement>(
    `input[aria-label="${label}"]`,
  )!;
  Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    "value",
  )!.set!.call(input, value);
  input.dispatchEvent(new Event("input", { bubbles: true }));
  await pause();
}
(window as any).runSmoke = async () => {
  await pause();
  await click("Add files");
  await click("Add directory");
  await click("Create project");
  await waitFor(() => document.body.innerText.includes("Files · 1"));
  document
    .querySelector<HTMLButtonElement>('[aria-label="Project settings"]')!
    .click();
  await pause();
  await click("Add SSH connection");
  await edit("SSH host", "fixture-host");
  await click("Add remote directory");
  await edit("Remote directory", "/research/data");
  await click("Test connection");
  if (!document.body.innerText.includes("directory is reachable"))
    throw new Error("Draft test feedback missing");
  await click("Save");
  const source = document.querySelector<HTMLButtonElement>(
    'button[title^="/research/data"]',
  );
  if (!source?.querySelector(".bg-green-500"))
    throw new Error("Reachable SSH source not shown in sidebar");
  source.click();
  await pause();
  function openSavedConnection() {
    const summary = [...document.querySelectorAll("summary")].find((s) =>
      s.textContent?.includes("fixture-host"),
    );
    if (!summary || summary.closest("details")?.open)
      throw new Error("Saved connection should start collapsed");
    summary.click();
  }
  openSavedConnection();
  await waitFor(
    () =>
      document.querySelector<HTMLInputElement>('[aria-label="SSH host"]')
        ?.value === "fixture-host",
  );
  await click("Add remote directory");
  if (document.activeElement?.getAttribute("aria-label") !== "Remote directory")
    throw new Error("New remote path was not focused");
  await edit("Remote directory", "/data1/platform/code/worker/reports/");
  await click("Test connection");
  await click("Add remote directory");
  await click("Save");
  const remote = settings.sources.filter((s) => s.connectionId);
  if (
    remote.length !== 2 ||
    remote[0].path !== "/research/data" ||
    remote[1].path !== "/data1/platform/code/worker/reports/" ||
    remote[0].connectionId !== remote[1].connectionId
  )
    throw new Error(
      "Adding a second directory changed the first or saved a blank row",
    );
  source.click();
  await pause();
  openSavedConnection();
  await click("Remove connection");
  await click("Save");
  if (settings.sources.length !== 2 || settings.connections?.length)
    throw new Error("Connection removal left stale sources");
  document
    .querySelector<HTMLButtonElement>('[aria-label="Project settings"]')!
    .click();
  await pause();
  await click("Add URL");
  const urlField = document.querySelector<HTMLInputElement>(
    'input[aria-label="Source URL"]',
  );
  if (
    !urlField ||
    document.activeElement !== urlField ||
    urlField.getBoundingClientRect().bottom > window.innerHeight
  )
    throw new Error("Added URL field is not visible and focused");
  if (!button("Add URL").parentElement?.nextElementSibling?.contains(urlField))
    throw new Error("New URL was not inserted directly below the add buttons");
  await edit("Source URL", "https://example.org/model#2.3");
  await click("Test connection");
  await waitFor(() => document.body.innerText.includes("2.3 Model Training"));
  await click("Save");
  await waitFor(
    () =>
      !!document.querySelector(
        'button[title^="https://example.org/model#2.3"] .bg-green-500',
      ),
  );
  document
    .querySelector<HTMLButtonElement>('[aria-label="Project settings"]')!
    .click();
  await pause();
  await click("Add SSH connection");
  const host = document.querySelector<HTMLInputElement>(
    'input[aria-label="SSH host"]',
  );
  if (
    !host ||
    document.activeElement !== host ||
    !button("Add SSH connection").parentElement?.nextElementSibling?.contains(
      host,
    ) ||
    host.getBoundingClientRect().bottom > window.innerHeight
  )
    throw new Error(
      "New SSH connection is not visible and focused above existing URL sources",
    );
  await edit("SSH host", "second-host");
  return {
    ok: true,
    checks: [
      "creation editor",
      "file import",
      "grouped file availability",
      "project settings",
      "SSH connection and directory",
      "test feedback",
      "sidebar availability",
      "reopen",
      "second directory on saved connection",
      "remove",
    ],
  };
};
