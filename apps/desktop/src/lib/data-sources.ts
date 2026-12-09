import { invoke } from "@/lib/backend";
export interface DataSource {
  id: string;
  name: string;
  path: string;
  kind?: "file" | "directory" | "remoteDirectory" | "http" | "serviceApi";
  connectionId?: string;
}
export interface ProjectSettings {
  revision: number;
  apiGuidance?: Record<string, string>;
  optimizeImportedImages?: boolean;
  fileSourcesMigrated?: boolean;
  completionAliases?: Record<string, string>;
  instructions: string;
  sources: DataSource[];
  connections?: SshConnection[];
  pendingImports?: { path: string; destination: string }[];
}
export interface SourceStatus {
  id: string;
  reachable: boolean;
  error: string | null;
}
export const getProjectSettings = (projectId: string) =>
  invoke<ProjectSettings>("project_service", {
    projectId,
    operation: "settings_get",
    args: {},
  });
export const saveProjectSettings = (projectId: string, args: ProjectSettings) =>
  invoke<ProjectSettings>("project_service", {
    projectId,
    operation: "settings_set",
    args,
  });
export const getSourceStatus = (projectId: string) =>
  invoke<SourceStatus[]>("project_service", {
    projectId,
    operation: "sources_status",
    args: {},
  });
export function openSourceSettings(projectId: string) {
  window.dispatchEvent(
    new CustomEvent("prism-source-settings", { detail: projectId }),
  );
}

export interface SshConnection {
  id: string;
  name: string;
  host: string;
  executable: string;
  socket: string;
  port: number | null;
  tokenFile: string;
}
export const testRemoteSource = (
  projectId: string,
  connection: SshConnection,
  path: string,
) =>
  invoke<{ reachable: boolean }>("project_service", {
    projectId,
    operation: "source_test",
    args: { connection, path },
  });

export async function saveSourcesWithFiles(
  projectId: string,
  root: string,
  settings: ProjectSettings,
  files: string[],
) {
  const { scanProjectFolder } = await import("./tauri/fs");
  const { isImageUpload, projectImageFolder } = await import(
    "./project-images"
  );
  const scan = files.some(isImageUpload) ? await scanProjectFolder(root) : null;
  const folder = scan
    ? projectImageFolder(
        scan.folders,
        scan.files.map((f) => f.relativePath),
      )
    : "prism-uploads";
  const pendingImports = [...new Set(files)].map((path) => ({
    path,
    destination: `${isImageUpload(path) ? folder : "attachments"}/${path.split(/[/\\]/).pop()}`,
  }));
  return saveProjectSettings(projectId, { ...settings, pendingImports });
}

export function isUrlSource(source: DataSource) {
  return source.kind === "http" || source.kind === "serviceApi";
}
const urlChecks = new Map<string, { reachable: boolean; message: string }>();
function checkKey(source: DataSource) {
  return JSON.stringify([source.id, source.kind, source.path]);
}
export function lastUrlCheck(source: DataSource) {
  return urlChecks.get(checkKey(source));
}
export async function testUrlSource(projectId: string, source: DataSource) {
  let result;
  try {
    const { status, title, excerpt, missingAnchor } = await invoke<{
      status: number;
      title?: string;
      excerpt?: string;
      missingAnchor?: boolean;
    }>("project_service", {
      projectId,
      operation: "url_source_test",
      args: { kind: source.kind, path: source.path },
    });
    const baseOnly =
      source.kind === "serviceApi" && [404, 405].includes(status);
    result = {
      reachable: (status >= 200 && status < 300) || baseOnly,
      message: baseOnly
        ? `Server reachable. No GET endpoint at the base URL (HTTP ${status}).`
        : source.kind === "http" && status >= 200 && status < 300
          ? [
              missingAnchor && "Section not found.",
              title,
              excerpt || "Preview unavailable.",
            ]
              .filter(Boolean)
              .join(" · ")
          : `HTTP ${status}`,
    };
  } catch (e) {
    result = { reachable: false, message: String(e) };
  }
  urlChecks.set(checkKey(source), result);
  window.dispatchEvent(new Event("prism-url-tested"));
  return result;
}
