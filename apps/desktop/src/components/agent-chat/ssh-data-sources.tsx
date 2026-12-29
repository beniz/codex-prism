import {
  ChevronRightIcon,
  FolderIcon,
  PlusIcon,
  Settings2Icon,
} from "lucide-react";
import { useState, useRef, type Dispatch, type SetStateAction } from "react";
import { Button } from "@/components/ui/button";
import {
  testRemoteSource,
  type DataSource,
  type ProjectSettings,
  type SshConnection,
} from "@/lib/data-sources";

export function SshDataSources({
  projectId,
  settings,
  setSettings,
  disabled,
  connection,
  focusHost,
}: {
  projectId: string;
  settings: ProjectSettings;
  setSettings: Dispatch<SetStateAction<ProjectSettings>>;
  disabled: boolean;
  connection: SshConnection;
  focusHost: boolean;
}) {
  const [tests, setTests] = useState<
    Record<string, { fingerprint: string; message: string }>
  >({});
  const [testing, setTesting] = useState<string | null>(null);
  const update = (id: string, patch: Partial<SshConnection>) =>
    setSettings((old) => ({
      ...old,
      connections: old.connections?.map((c) =>
        c.id === id ? { ...c, ...patch } : c,
      ),
    }));
  async function test(id: string, path: string) {
    const fingerprint = JSON.stringify([connection, path]);
    setTesting(id);
    try {
      await testRemoteSource(projectId, connection, path);
      setTests((old) => ({
        ...old,
        [id]: {
          fingerprint,
          message: "Connected · directory is reachable",
        },
      }));
    } catch (error) {
      setTests((old) => ({
        ...old,
        [id]: { fingerprint, message: String(error) },
      }));
    } finally {
      setTesting(null);
    }
  }
  const pendingHostFocus = useRef(focusHost);
  const pendingDirectory = useRef<string | null>(null);
  const sources = settings.sources.filter(
    (s) => s.connectionId === connection.id,
  );
  // Opening a blank row must not submit an empty directory on Save.
  const [blank, setBlank] = useState<DataSource | null>(null);
  const [newIds, setNewIds] = useState<string[]>([]);
  function addDirectory() {
    const id = crypto.randomUUID();
    pendingDirectory.current = id;
    setNewIds((old) => [id, ...old]);
    setBlank({
      id,
      name: "Remote data",
      kind: "remoteDirectory",
      path: "",
      connectionId: connection.id,
    });
  }
  function editDirectory(source: DataSource, patch: Partial<DataSource>) {
    const next = { ...source, ...patch };
    if (source.id === blank?.id) {
      setBlank(null);
      setSettings((old) => ({ ...old, sources: [...old.sources, next] }));
    } else {
      setSettings((old) => ({
        ...old,
        sources: old.sources.map((s) => (s.id === source.id ? next : s)),
      }));
    }
  }
  const directories = [...(blank ? [blank] : []), ...sources.slice().reverse()];
  return (
    <fieldset
      key={connection.id}
      disabled={disabled}
      className="min-w-0 space-y-3"
    >
      <legend className="sr-only">SSH connection</legend>
      <details open={focusHost} className="group/settings">
        <summary className="flex cursor-pointer list-none items-center gap-2 text-muted-foreground text-sm hover:text-foreground [&::-webkit-details-marker]:hidden">
          <Settings2Icon className="size-4" /> Connection settings
          <ChevronRightIcon className="size-3.5 group-open/settings:rotate-90" />
        </summary>
        <div className="mt-3 space-y-3">
          <div className="grid gap-3 [grid-template-columns:repeat(auto-fit,minmax(min(100%,14rem),1fr))]">
            <label className="block text-xs">
              <span className="source-field-label">Connection name</span>
              <input
                aria-label="SSH connection name"
                className="mt-1 w-full rounded border bg-background p-1 text-sm"
                value={connection.name}
                onChange={(e) =>
                  update(connection.id, { name: e.target.value })
                }
              />
            </label>
            <label className="block text-xs">
              <span className="source-field-label">SSH host or alias</span>
              <input
                ref={(input) => {
                  if (input && pendingHostFocus.current) {
                    pendingHostFocus.current = false;
                    input.focus();
                    input.scrollIntoView?.({ block: "nearest" });
                  }
                }}
                aria-label="SSH host"
                className="mt-1 w-full rounded border bg-background p-1 text-sm"
                placeholder="user@research-host"
                value={connection.host}
                onChange={(e) =>
                  update(connection.id, { host: e.target.value })
                }
              />
            </label>
          </div>
          <details>
            <summary className="source-field-label cursor-pointer text-xs">
              Connection options
            </summary>
            <div className="mt-2 space-y-2">
              <label className="block text-xs">
                <span className="source-field-label">Transport</span>
                <select
                  aria-label="SSH transport"
                  className="ml-2 rounded border bg-background p-1"
                  value={connection.port == null ? "socket" : "websocket"}
                  onChange={(e) =>
                    update(connection.id, {
                      port: e.target.value === "socket" ? null : 4500,
                      tokenFile: "",
                    })
                  }
                >
                  <option value="socket">Existing control socket</option>
                  <option value="websocket">Existing WebSocket listener</option>
                </select>
              </label>
              {connection.port == null ? (
                <>
                  <label className="block text-xs">
                    <span className="source-field-label">
                      Remote Codex executable
                    </span>
                    <input
                      aria-label="Remote Codex executable"
                      className="mt-1 w-full rounded border bg-background p-1 text-sm"
                      placeholder="Automatic (remote PATH and common installs)"
                      value={connection.executable}
                      onChange={(e) =>
                        update(connection.id, { executable: e.target.value })
                      }
                    />
                  </label>
                  <label className="block text-xs">
                    <span className="source-field-label">
                      Remote control socket
                    </span>
                    <input
                      aria-label="Remote control socket"
                      className="mt-1 w-full rounded border bg-background p-1 text-sm"
                      placeholder="Automatic (Codex default socket)"
                      value={connection.socket}
                      onChange={(e) =>
                        update(connection.id, { socket: e.target.value })
                      }
                    />
                  </label>
                </>
              ) : (
                <>
                  <label className="block text-xs">
                    <span className="source-field-label">
                      Remote loopback port
                    </span>
                    <input
                      aria-label="Remote loopback port"
                      type="number"
                      min={1}
                      max={65535}
                      className="ml-2 rounded border bg-background p-1 text-sm"
                      value={connection.port}
                      onChange={(e) =>
                        update(connection.id, {
                          port: Number(e.target.value),
                        })
                      }
                    />
                  </label>
                  <label className="block text-xs">
                    <span className="source-field-label">
                      Remote token file (optional)
                    </span>
                    <input
                      aria-label="Remote token file"
                      className="mt-1 w-full rounded border bg-background p-1 text-sm"
                      placeholder="/absolute/path/to/token"
                      value={connection.tokenFile}
                      onChange={(e) =>
                        update(connection.id, { tokenFile: e.target.value })
                      }
                    />
                  </label>
                </>
              )}
            </div>
          </details>
          <p className="text-muted-foreground text-xs">
            Linux and macOS hosts use your SSH configuration and keys. Prism
            never starts or installs a remote server. If needed, connect the
            host in ChatGPT Settings → Connections first. Remote agents work in
            scratch directories and are instructed to leave sources unchanged.
          </p>
        </div>
      </details>
      <div className="flex flex-wrap items-center justify-between gap-2 border-t pt-3">
        <h5 className="font-medium text-sm">Remote directories</h5>
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={!!blank || sources.some((s) => !s.path.trim())}
          onClick={addDirectory}
        >
          <PlusIcon />
          Add remote directory
        </Button>
      </div>
      {directories.length > 0 && (
        <div className="divide-y overflow-hidden rounded-md border bg-background">
          {directories.map((source) => {
            const isNew = newIds.includes(source.id);
            const result = tests[source.id];
            const valid =
              source.path.startsWith("/") &&
              /[^/]/.test(source.path) &&
              !source.path
                .split("/")
                .some((part) => part === "." || part === "..");
            return (
              <details key={source.id} open={isNew} className="group/directory">
                <summary className="flex cursor-pointer list-none items-center gap-3 px-3 py-2 hover:bg-muted/40 [&::-webkit-details-marker]:hidden">
                  <FolderIcon className="size-4 shrink-0 text-violet-600 dark:text-violet-400" />
                  <span className="min-w-0 flex-1">
                    <span
                      className="block truncate font-medium text-sm"
                      title={source.name}
                    >
                      {source.name || "Untitled"}
                    </span>
                    <span className="block break-all text-muted-foreground text-xs">
                      {source.path || "Enter a remote directory"}
                    </span>
                  </span>
                  {isNew && (
                    <span className="font-medium text-sky-700 text-xs dark:text-sky-300">
                      New
                    </span>
                  )}
                  <ChevronRightIcon className="size-3.5 shrink-0 text-muted-foreground group-open/directory:rotate-90" />
                </summary>
                <div className="space-y-2 px-3 pt-1 pb-3 sm:pl-10">
                  {settings.completionAliases?.[source.id] && (
                    <p className="text-muted-foreground text-xs">
                      Completion: @{settings.completionAliases[source.id]}:/
                    </p>
                  )}
                  <label className="block text-xs">
                    <span className="source-field-label">
                      Remote source name
                    </span>
                    <input
                      aria-label="Remote source name"
                      className="mt-1 w-full rounded border bg-background p-1 text-sm"
                      value={source.name}
                      onChange={(e) =>
                        editDirectory(source, { name: e.target.value })
                      }
                    />
                  </label>
                  <label className="block text-xs">
                    <span className="source-field-label">Remote directory</span>
                    <input
                      aria-label="Remote directory"
                      aria-invalid={!valid && source !== blank}
                      ref={(input) => {
                        if (input && pendingDirectory.current === source.id) {
                          pendingDirectory.current = null;
                          input.focus();
                          input.scrollIntoView?.({ block: "nearest" });
                        }
                      }}
                      className="mt-1 w-full rounded border bg-background p-1 text-sm"
                      placeholder="/absolute/path/to/data"
                      value={source.path}
                      onChange={(e) =>
                        editDirectory(source, { path: e.target.value })
                      }
                    />
                  </label>
                  {!valid && source !== blank && (
                    <p className="text-destructive text-xs">
                      Enter an absolute directory such as /data/reports, without
                      . or .. segments.
                    </p>
                  )}
                  <div className="flex flex-wrap gap-2">
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      disabled={
                        disabled || !!testing || !valid || !connection.host
                      }
                      onClick={() => void test(source.id, source.path)}
                    >
                      {testing === source.id ? "Testing…" : "Test connection"}
                    </Button>
                    <Button
                      variant="ghost"
                      onClick={() =>
                        source === blank
                          ? setBlank(null)
                          : setSettings((old) => ({
                              ...old,
                              sources: old.sources.filter(
                                (s) => s.id !== source.id,
                              ),
                            }))
                      }
                    >
                      Remove directory
                    </Button>
                  </div>
                  {result?.fingerprint ===
                    JSON.stringify([connection, source.path]) && (
                    <p role="status" className="break-words text-xs">
                      {result.message}
                    </p>
                  )}
                </div>
              </details>
            );
          })}
        </div>
      )}
      <div className="flex justify-end">
        <Button
          variant="ghost"
          size="sm"
          className="text-muted-foreground hover:text-destructive"
          onClick={() =>
            setSettings((old) => ({
              ...old,
              connections: old.connections?.filter(
                (c) => c.id !== connection.id,
              ),
              sources: old.sources.filter(
                (s) => s.connectionId !== connection.id,
              ),
            }))
          }
        >
          Remove connection
        </Button>
      </div>
    </fieldset>
  );
}
