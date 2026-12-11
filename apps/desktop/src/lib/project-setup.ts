import { invoke } from "./backend";
import type { DataSource, ProjectSettings } from "./data-sources";
import { getProjectNameError } from "./project-name";

export interface SetupDraft {
  projectName: string;
  parentDirectory: string | null;
  firstTask: string;
  settings: ProjectSettings;
  files: string[];
}

interface SetupReply {
  reply: string;
  projectName: string | null;
  parentDirectory: string | null;
  firstTask: string | null;
  instructions: string | null;
  addSources: {
    kind: NonNullable<DataSource["kind"]>;
    name: string;
    path: string;
    host: string | null;
    replacesId: string | null;
  }[];
  removeSourceIds: string[];
  removeFiles: string[];
}

export const validateParent = (path: string) =>
  invoke<void>("project_validate_parent", { path });
export const closeSetup = (sessionId: string) =>
  invoke<void>("close_project_setup", { sessionId });
export function sendSetup(request: {
  sessionId: string;
  turnId: string;
  first: boolean;
  message: string;
  model: string;
  effort: string;
  draft: SetupDraft;
  template: object;
}) {
  return invoke<SetupReply>("project_setup_turn", { request });
}

export function mergeSetup(
  base: SetupDraft,
  current: SetupDraft,
  response: SetupReply,
  messages: string[],
) {
  const skipped = new Set<string>();
  function scalar<T>(
    label: string,
    before: T,
    now: T,
    suggestion: T | null,
  ): T {
    if (suggestion === null || suggestion === now) return now;
    if (before === now) return suggestion;
    skipped.add(label);
    return now;
  }
  const sources = [...current.settings.sources];
  const connections = [...(current.settings.connections ?? [])];
  const files = new Set(current.files);
  const apiGuidance = { ...current.settings.apiGuidance };
  const hostFor = (draft: SetupDraft, s: DataSource) =>
    draft.settings.connections?.find((c) => c.id === s.connectionId)?.host;
  const knownLocations = new Set([
    base.parentDirectory,
    ...base.files,
    ...base.settings.sources.map((s) => s.path),
    ...(base.settings.connections ?? []).map((c) => c.host),
  ]);
  const supplied = (location: string) =>
    knownLocations.has(location) ||
    messages.some((text) => {
      // Match a whole location, including quoted paths with spaces and host:/path.
      let index = text.indexOf(location);
      while (location && index >= 0) {
        const prefix = text.slice(0, index);
        const suffix = text.slice(index + location.length);
        if (
          (!prefix || /[\s`"'(=:]$/.test(prefix)) &&
          (!suffix ||
            /^[\s`"'),;:!?]/.test(suffix) ||
            /^\.(?:\s|$)/.test(suffix))
        )
          return true;
        index = text.indexOf(location, index + 1);
      }
      return false;
    });
  const missing = new Set<string>();
  function removeOriginal(id: string) {
    const before = base.settings.sources.find((s) => s.id === id);
    const index = sources.findIndex((s) => s.id === id);
    if (
      !before ||
      index < 0 ||
      JSON.stringify(before) !== JSON.stringify(sources[index]) ||
      hostFor(base, before) !== hostFor(current, sources[index]) ||
      current.settings.apiGuidance?.[id] !== base.settings.apiGuidance?.[id]
    ) {
      skipped.add(before?.name || "Data sources");
      return false;
    }
    sources.splice(index, 1);
    return true;
  }
  for (const id of response.removeSourceIds) {
    if (removeOriginal(id)) delete apiGuidance[id];
  }
  for (const path of response.removeFiles) {
    if (base.files.includes(path)) files.delete(path);
  }
  for (const { kind, path, host, name, replacesId } of response.addSources) {
    if (!supplied(path) || (host && !supplied(host))) {
      missing.add("the exact source location");
      continue;
    }
    if (
      kind === "remoteDirectory" &&
      base.settings.connections?.some((c) => c.host === host) &&
      !connections.some((c) => c.host === host)
    ) {
      skipped.add(host || path);
      continue;
    }
    if (kind === "file") {
      if (base.files.includes(path) && !current.files.includes(path))
        skipped.add(path);
      else if (!replacesId || removeOriginal(replacesId)) files.add(path);
      continue;
    }
    const matches = (s: DataSource, draft: SetupDraft) =>
      s.kind === kind &&
      s.path === path &&
      hostFor(draft, s) === (host ?? undefined);
    if (
      base.settings.sources.some((s) => matches(s, base)) &&
      !current.settings.sources.some((s) => matches(s, current))
    ) {
      skipped.add(name || path);
      continue;
    }
    if (replacesId && !removeOriginal(replacesId)) continue;
    let connectionId: string | undefined;
    if (kind === "remoteDirectory" && host) {
      let connection = connections.find((c) => c.host === host);
      if (!connection) {
        connection = {
          id: crypto.randomUUID(),
          name: host,
          host,
          executable: "",
          socket: "",
          port: null,
          tokenFile: "",
        };
        connections.push(connection);
      }
      connectionId = connection.id;
    }
    if (
      sources.some(
        (s) =>
          s.kind === kind && s.path === path && s.connectionId === connectionId,
      )
    )
      continue;
    sources.push({
      id: replacesId || crypto.randomUUID(),
      kind,
      name: name || path,
      path,
      connectionId,
    });
  }
  if (response.projectName) {
    const error = getProjectNameError(response.projectName);
    if (error) throw new Error(error);
  }
  let parent = response.parentDirectory;
  if (parent !== null && (!parent || !supplied(parent))) {
    parent = null;
    missing.add("the absolute parent directory");
  }
  const draft: SetupDraft = {
    projectName: scalar(
      "Project name",
      base.projectName,
      current.projectName,
      response.projectName,
    ),
    firstTask: scalar(
      "First task",
      base.firstTask,
      current.firstTask,
      response.firstTask,
    ),
    parentDirectory: scalar(
      "Project location",
      base.parentDirectory,
      current.parentDirectory,
      parent,
    ),
    settings: {
      ...current.settings,
      sources,
      connections,
      apiGuidance,
      instructions: scalar(
        "Shared project instructions",
        base.settings.instructions,
        current.settings.instructions,
        response.instructions,
      ),
    },
    files: [...files],
  };
  const reply = [
    response.reply,
    missing.size
      ? `Please supply ${[...missing].join(" and ")} before I fill it in.`
      : "",
    skipped.size ? `Kept your edits to ${[...skipped].join(", ")}.` : "",
  ]
    .filter(Boolean)
    .join("\n");
  return { draft, reply };
}
