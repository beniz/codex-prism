import {
  type ReactNode,
  type Dispatch,
  type SetStateAction,
  useRef,
  useState,
} from "react";
import {
  type DataSource,
  type SshConnection,
  type ProjectSettings,
  isUrlSource,
  lastUrlCheck,
  testUrlSource,
} from "@/lib/data-sources";
import { open } from "@/lib/backend/desktop-host";
import { Button } from "@/components/ui/button";
import { SshDataSources } from "./agent-chat/ssh-data-sources";
import {
  ChevronRightIcon,
  FileIcon,
  FolderIcon,
  GlobeIcon,
  ServerIcon,
  type LucideIcon,
} from "lucide-react";

function SourceGroup({
  title,
  icon: Icon,
  color,
  rows,
}: {
  title: string;
  icon: LucideIcon;
  color: string;
  rows: ReactNode[];
}) {
  if (!rows.length) return null;
  return (
    <details open className="group/list rounded-lg border">
      <summary className="flex cursor-pointer list-none items-center gap-2 rounded-lg bg-muted/50 px-3 py-2 font-medium text-sm [&::-webkit-details-marker]:hidden">
        <Icon className={`size-4 ${color}`} />
        {title}
        <span className="text-muted-foreground text-xs tabular-nums">
          {rows.length}
        </span>
        <ChevronRightIcon className="ml-auto size-4 text-muted-foreground group-open/list:rotate-90" />
      </summary>
      <div className="divide-y border-t">{rows}</div>
    </details>
  );
}

function SourceRow({
  name,
  path,
  type,
  children,
  expanded = false,
}: {
  name: string;
  path: string;
  type: string;
  children: ReactNode;
  expanded?: boolean;
}) {
  // Mount editors on first use and keep their draft state when collapsed.
  const [visited, setVisited] = useState(expanded);
  return (
    <details
      open={expanded}
      className="group/row min-w-0"
      onToggle={(event) => {
        if (event.currentTarget.open) setVisited(true);
      }}
    >
      <summary className="flex cursor-pointer list-none items-center gap-3 px-3 py-2 hover:bg-muted/40 [&::-webkit-details-marker]:hidden">
        <ChevronRightIcon className="size-3.5 shrink-0 text-muted-foreground group-open/row:rotate-90" />
        <span className="min-w-0 flex-1">
          <span className="block truncate font-medium text-sm" title={name}>
            {name || "Untitled"}
          </span>
          {path && (
            <span
              className="block truncate text-muted-foreground text-xs"
              title={path}
            >
              {path}
            </span>
          )}
        </span>
        <span className="shrink-0 rounded bg-muted px-2 py-0.5 text-muted-foreground text-xs">
          {type}
        </span>
      </summary>
      {visited && (
        <div className="ml-4 space-y-2 border-l bg-muted/15 px-3 py-3 [overflow-wrap:anywhere] sm:ml-5 sm:pl-5">
          {children}
        </div>
      )}
    </details>
  );
}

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
  const [draftIds, setDraftIds] = useState<string[]>([]);
  function addConnection() {
    const id = crypto.randomUUID();
    setDraftIds((old) => [id, ...old]);
    setSettings((old) => ({
      ...old,
      connections: [
        ...(old.connections ?? []),
        {
          id,
          name: "Remote research",
          host: "",
          executable: "",
          socket: "",
          port: null,
          tokenFile: "",
        },
      ],
    }));
  }
  function addUrl() {
    const source: DataSource = {
      id: crypto.randomUUID(),
      name: "Web source",
      kind: "http",
      path: "",
    };
    pendingUrlFocus.current = source.id;
    setDraftIds((old) => [source.id, ...old]);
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
      if (directory) {
        const directories = paths.map((path) => ({
          id: crypto.randomUUID(),
          name: path.split(/[/\\]/).filter(Boolean).pop() || path,
          path,
          kind: "directory" as const,
        }));
        setDraftIds((old) => [...directories.map((d) => d.id), ...old]);
        setSettings((old) => ({
          ...old,
          sources: [...old.sources, ...directories],
        }));
      } else setFiles((old) => [...new Set([...old, ...paths])]);
      setError(null);
    } catch (e) {
      setError(String(e));
    }
  }
  function renderSource(source: DataSource) {
    return (
      <SourceRow
        key={source.id}
        name={source.name}
        path={source.path}
        type={
          source.kind === "http"
            ? "HTTP"
            : source.kind === "serviceApi"
              ? "API"
              : source.kind === "file"
                ? "File"
                : "Directory"
        }
        expanded={draftIds.includes(source.id) && isUrlSource(source)}
      >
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
                    input.scrollIntoView?.({ block: "nearest" });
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
      </SourceRow>
    );
  }
  function renderConnection(connection: SshConnection) {
    const directories = settings.sources.filter(
      (s) => s.connectionId === connection.id,
    );
    return (
      <SourceRow
        key={connection.id}
        name={connection.name}
        path={connection.host}
        type={
          directories.length === 1
            ? "1 directory"
            : `${directories.length} directories`
        }
        expanded={draftIds.includes(connection.id)}
      >
        <SshDataSources
          connection={connection}
          focusHost={draftIds.includes(connection.id)}
          projectId={projectId}
          settings={settings}
          setSettings={setSettings}
          disabled={disabled}
        />
      </SourceRow>
    );
  }
  const connections = settings.connections ?? [];
  const existing = settings.sources.filter(
    (s) => !s.connectionId && !draftIds.includes(s.id),
  );
  const savedConnections = connections.filter((c) => !draftIds.includes(c.id));
  const drafts = draftIds.flatMap((id) => {
    const connection = connections.find((c) => c.id === id);
    if (connection) return [renderConnection(connection)];
    const source = settings.sources.find((s) => s.id === id);
    return source ? [renderSource(source)] : [];
  });
  return (
    <div className="min-w-0 space-y-4">
      <section
        aria-label="Add data sources"
        className="space-y-3 rounded-lg border border-sky-500/25 bg-sky-500/5 p-3"
      >
        <div className="flex flex-wrap items-center gap-2">
          <Button
            type="button"
            variant="outline"
            disabled={disabled || filesLocked}
            onClick={() => void add(false)}
          >
            <FileIcon />
            Add files
          </Button>
          <Button
            type="button"
            variant="outline"
            disabled={disabled}
            onClick={() => void add(true)}
          >
            <FolderIcon />
            Add directory
          </Button>
          <Button
            type="button"
            variant="outline"
            disabled={disabled}
            onClick={addUrl}
          >
            <GlobeIcon />
            Add URL
          </Button>
          <Button
            type="button"
            variant="outline"
            disabled={disabled}
            onClick={addConnection}
          >
            <ServerIcon />
            Add SSH connection
          </Button>
        </div>
        {(drafts.length > 0 || files.length > 0) && (
          <div>
            <p className="mb-1 font-medium text-sky-800 text-xs dark:text-sky-300">
              New sources
            </p>
            <div className="divide-y rounded-md border bg-background">
              {drafts}
              {files.map((path) => (
                <div
                  key={path}
                  className="flex items-center gap-2 px-3 py-2 text-xs"
                >
                  <FileIcon className="size-4 shrink-0" />
                  <span className="min-w-0 flex-1 break-all">
                    {path} · to be copied
                  </span>
                  <Button
                    type="button"
                    disabled={disabled}
                    variant="ghost"
                    size="sm"
                    onClick={() =>
                      setFiles((old) => old.filter((p) => p !== path))
                    }
                  >
                    Remove
                  </Button>
                </div>
              ))}
            </div>
          </div>
        )}
        <details>
          <summary className="cursor-pointer text-muted-foreground text-xs">
            File import options
          </summary>
          <div className="mt-2 space-y-2">
            <label className="flex items-center gap-2 text-xs">
              <input
                type="checkbox"
                checked={settings.optimizeImportedImages ?? true}
                disabled={disabled || filesLocked}
                onChange={(e) => {
                  const checked = e.target.checked;
                  setSettings((old) => ({
                    ...old,
                    optimizeImportedImages: checked,
                  }));
                }}
              />
              Import PNG and BMP images as JPEG copies (quality 90). Images with
              transparency or animation keep their format.
            </label>
            <p className="text-muted-foreground text-xs">
              Files are copied into the project when saved. Directories stay
              external. Removing a file source keeps its file in the project.
            </p>
          </div>
        </details>
        {filesLocked && (
          <p className="text-xs">
            Resolve the review or interrupted application to add files.
          </p>
        )}
        {error && (
          <p role="alert" className="text-destructive text-xs">
            {error}
          </p>
        )}
      </section>
      {(existing.length > 0 || savedConnections.length > 0) && (
        <section aria-label="Project sources" className="space-y-3">
          <h4 className="font-semibold text-sm">Project sources</h4>
          <SourceGroup
            title="URLs and APIs"
            icon={GlobeIcon}
            color="text-sky-600 dark:text-sky-400"
            rows={existing.filter(isUrlSource).map(renderSource)}
          />
          <SourceGroup
            title="SSH connections"
            icon={ServerIcon}
            color="text-violet-600 dark:text-violet-400"
            rows={savedConnections.map(renderConnection)}
          />
          <SourceGroup
            title="Local directories"
            icon={FolderIcon}
            color="text-amber-600 dark:text-amber-400"
            rows={existing
              .filter((s) => !isUrlSource(s) && s.kind !== "file")
              .map(renderSource)}
          />
          <SourceGroup
            title="Files"
            icon={FileIcon}
            color="text-emerald-600 dark:text-emerald-400"
            rows={existing.filter((s) => s.kind === "file").map(renderSource)}
          />
        </section>
      )}
    </div>
  );
}
