import { type Dispatch, type SetStateAction, useRef, useState } from "react";
import {
  type DataSource,
  type ProjectSettings,
  isUrlSource,
  lastUrlCheck,
  testUrlSource,
} from "@/lib/data-sources";
import { open } from "@/lib/backend/desktop-host";
import { Button } from "@/components/ui/button";
import { SshDataSources } from "./agent-chat/ssh-data-sources";
export function DataSourceEditor({
  projectId = "",
  settings,
  setSettings,
  files,
  setFiles,
  disabled = false,
  filesLocked = false,
}: {
  projectId?: string;
  settings: ProjectSettings;
  setSettings: Dispatch<SetStateAction<ProjectSettings>>;
  files: string[];
  setFiles: Dispatch<SetStateAction<string[]>>;
  disabled?: boolean;
  filesLocked?: boolean;
}) {
  const [error, setError] = useState<string | null>(null);
  const [testing, setTesting] = useState<string | null>(null);
  const pendingUrlFocus = useRef<string | null>(null);
  function addUrl() {
    const source: DataSource = {
      id: crypto.randomUUID(),
      name: "Web source",
      kind: "http",
      path: "",
    };
    pendingUrlFocus.current = source.id;
    setSettings((old) => ({ ...old, sources: [source, ...old.sources] }));
  }
  function patch(id: string, update: Partial<DataSource>) {
    setSettings((old) => ({
      ...old,
      sources: old.sources.map((s) => (s.id === id ? { ...s, ...update } : s)),
    }));
  }
  async function add(directory: boolean) {
    try {
      const selected = await open({
        directory,
        multiple: true,
        title: directory
          ? "Add data source directories"
          : "Add data source files",
      });
      if (!selected) return;
      const paths = Array.isArray(selected) ? selected : [selected];
      if (directory)
        setSettings((old) => ({
          ...old,
          sources: [
            ...old.sources,
            ...paths.map((path) => ({
              id: crypto.randomUUID(),
              name: path.split(/[/\\]/).filter(Boolean).pop() || path,
              path,
              kind: "directory" as const,
            })),
          ],
        }));
      else setFiles((old) => [...new Set([...old, ...paths])]);
      setError(null);
    } catch (e) {
      setError(String(e));
    }
  }
  function renderSource(source: DataSource) {
    return (
      <div key={source.id} className="space-y-2 rounded border p-2">
        <div className="flex items-end gap-2">
          <label className="grid min-w-0 flex-1 gap-1 text-xs">
            <span className="source-field-label">Source name</span>
            <input
              aria-label="Source name"
              className="min-w-0 rounded border bg-background p-1 text-sm"
              disabled={disabled}
              value={source.name}
              onChange={(e) =>
                setSettings((old) => ({
                  ...old,
                  sources: old.sources.map((s) =>
                    s.id === source.id ? { ...s, name: e.target.value } : s,
                  ),
                }))
              }
            />
          </label>
          <Button
            variant="ghost"
            disabled={disabled}
            onClick={() =>
              setSettings((old) => ({
                ...old,
                sources: old.sources.filter((s) => s.id !== source.id),
              }))
            }
          >
            Remove
          </Button>
        </div>
        {isUrlSource(source) ? (
          <div className="grid gap-2 text-xs">
            <label className="grid gap-1">
              <span className="source-field-label">Connector</span>
              <select
                className="rounded border bg-background p-1 text-sm"
                disabled={disabled}
                value={source.kind}
                onChange={(e) =>
                  patch(source.id, {
                    kind: e.target.value as DataSource["kind"],
                  })
                }
              >
                <option value="http">Generic HTTP</option>
                <option value="serviceApi">Service API</option>
              </select>
            </label>
            <label className="grid gap-1">
              <span className="source-field-label">Source URL</span>
              <input
                ref={(input) => {
                  if (input && pendingUrlFocus.current === source.id) {
                    pendingUrlFocus.current = null;
                    input.focus();
                    input.scrollIntoView({ block: "nearest" });
                  }
                }}
                aria-label="Source URL"
                className="rounded border bg-background p-1"
                disabled={disabled}
                placeholder="http://localhost:8097/"
                value={source.path}
                onChange={(e) => patch(source.id, { path: e.target.value })}
              />
            </label>
            {source.kind === "serviceApi" && (
              <>
                <p>
                  Agents can send GET and JSON POST requests under this URL. A
                  POST can change remote data.
                </p>
                <label className="grid gap-1">
                  <span className="source-field-label">API guidance</span>
                  <textarea
                    className="rounded border bg-background p-1 text-sm"
                    aria-label="API guidance"
                    placeholder="Optional API guidance or endpoint hints"
                    disabled={disabled}
                    value={settings.apiGuidance?.[source.id] ?? ""}
                    onChange={(e) => {
                      const value = e.target.value;
                      setSettings((old) => ({
                        ...old,
                        apiGuidance: { ...old.apiGuidance, [source.id]: value },
                      }));
                    }}
                  />
                </label>
              </>
            )}
            <Button
              variant="outline"
              disabled={disabled || !!testing || !source.path}
              onClick={async () => {
                setTesting(source.id);
                try {
                  await testUrlSource(projectId, source);
                } finally {
                  setTesting(null);
                }
              }}
            >
              {testing === source.id ? "Testing…" : "Test connection"}
            </Button>
            {lastUrlCheck(source)?.message}
          </div>
        ) : (
          <p className="break-all text-muted-foreground text-xs">
            <span className="source-field-label">
              {source.kind === "file" ? "File" : "Directory"}
            </span>{" "}
            · {source.path}
          </p>
        )}
        {settings.completionAliases?.[
          source.kind === "file"
            ? `files:${source.path.includes("/") ? source.path.split("/")[0] : ""}`
            : source.id
        ] && (
          <p className="text-muted-foreground text-xs">
            Completion: @
            {
              settings.completionAliases[
                source.kind === "file"
                  ? `files:${source.path.includes("/") ? source.path.split("/")[0] : ""}`
                  : source.id
              ]
            }
            :/
          </p>
        )}
      </div>
    );
  }
  return (
    <div className="space-y-2">
      <SshDataSources
        projectId={projectId}
        settings={settings}
        setSettings={setSettings}
        disabled={disabled}
        onAddDirectory={() => void add(true)}
        onAddUrl={addUrl}
        fileAction={
          <Button
            variant="outline"
            disabled={disabled || filesLocked}
            onClick={() => void add(false)}
          >
            Add files
          </Button>
        }
      >
        {settings.sources.filter(isUrlSource).map(renderSource)}
      </SshDataSources>
      <label className="flex items-center gap-2 text-xs">
        <input
          type="checkbox"
          checked={settings.optimizeImportedImages ?? true}
          disabled={disabled || filesLocked}
          onChange={(e) => {
            const checked = e.target.checked;
            setSettings((old) => ({ ...old, optimizeImportedImages: checked }));
          }}
        />
        Import PNG and BMP images as JPEG copies (quality 90). Images with
        transparency or animation keep their format.
      </label>
      {settings.sources
        .filter((s) => !s.connectionId && !isUrlSource(s))
        .map(renderSource)}
      {files.map((path) => (
        <div key={path} className="flex items-center gap-2 text-xs">
          <span className="min-w-0 flex-1 break-all">
            {path} · to be copied
          </span>
          <Button
            disabled={disabled}
            variant="ghost"
            onClick={() => setFiles((old) => old.filter((p) => p !== path))}
          >
            Remove
          </Button>
        </div>
      ))}
      <p className="text-muted-foreground text-xs">
        Files are copied into the project when saved. Directories stay external.
        Removing a file source keeps its file in the project.
        {filesLocked &&
          " Resolve the legacy review or interrupted application to add files."}
      </p>
      {error && (
        <p role="alert" className="text-destructive text-xs">
          {error}
        </p>
      )}
    </div>
  );
}
