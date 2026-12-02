import { type Dispatch, type SetStateAction, useState } from "react";
import { type DataSource, type ProjectSettings, isUrlSource, lastUrlCheck, testUrlSource } from "@/lib/data-sources";
import { open } from "@/lib/backend/desktop-host";
import { Button } from "@/components/ui/button";
import { SshDataSources } from "./agent-chat/ssh-data-sources";
export function DataSourceEditor({ projectId = "", settings, setSettings, files, setFiles, disabled = false, filesLocked = false }: {
  projectId?: string; settings: ProjectSettings; setSettings: Dispatch<SetStateAction<ProjectSettings>>;
  files: string[]; setFiles: Dispatch<SetStateAction<string[]>>; disabled?: boolean; filesLocked?: boolean;
}) {
  const [error, setError] = useState<string | null>(null);
  const [testing, setTesting] = useState<string | null>(null);
  function patch(id: string, update: Partial<DataSource>) {
    setSettings(old => ({...old, sources:old.sources.map(s => s.id === id ? {...s,...update} : s)}));
  }
  async function add(directory: boolean) {
    try {
      const selected = await open({ directory, multiple: true, title: directory ? "Add data source directories" : "Add data source files" });
      if (!selected) return;
      const paths = Array.isArray(selected) ? selected : [selected];
      if (directory) setSettings(old => ({ ...old, sources: [...old.sources, ...paths.map(path => ({ id: crypto.randomUUID(), name: path.split(/[/\\]/).filter(Boolean).pop() || path, path, kind: "directory" as const }))] }));
      else setFiles(old => [...new Set([...old, ...paths])]);
      setError(null);
    } catch (e) { setError(String(e)); }
  }
  return <div className="space-y-2">
    <SshDataSources projectId={projectId} settings={settings} setSettings={setSettings} disabled={disabled} onAddDirectory={() => void add(true)} fileAction={<><Button variant="outline" disabled={disabled || filesLocked} onClick={() => void add(false)}>Add files</Button><Button variant="outline" disabled={disabled} onClick={() => setSettings(old => ({...old,sources:[...old.sources,{id:crypto.randomUUID(),name:"Web source",kind:"http",path:""}]}))}>Add URL</Button></>} />
    <label className="flex items-center gap-2 text-xs">
      <input type="checkbox" checked={settings.optimizeImportedImages ?? true} disabled={disabled || filesLocked}
        onChange={e => { const checked = e.target.checked; setSettings(old => ({ ...old, optimizeImportedImages: checked })); }} />
      Import PNG and BMP images as JPEG copies (quality 90). Images with transparency or animation keep their format.
    </label>
    {settings.sources.filter(s => !s.connectionId).map(source => <div key={source.id} className="rounded border p-2">
      <div className="flex gap-2"><input aria-label="Source name" className="min-w-0 flex-1 rounded border bg-background p-1" disabled={disabled} value={source.name} onChange={e => setSettings(old => ({ ...old, sources: old.sources.map(s => s.id === source.id ? { ...s, name: e.target.value } : s) }))} /><Button variant="ghost" disabled={disabled} onClick={() => setSettings(old => ({ ...old, sources: old.sources.filter(s => s.id !== source.id) }))}>Remove</Button></div>
      {isUrlSource(source) ? <div className="grid gap-2 text-xs">
        <label>Connector <select disabled={disabled} value={source.kind} onChange={e => patch(source.id,{kind:e.target.value as DataSource["kind"]})}><option value="http">Generic HTTP</option><option value="serviceApi">Service API</option></select></label>
        <input aria-label="Source URL" className="rounded border bg-background p-1" disabled={disabled} placeholder="http://localhost:8097/" value={source.path} onChange={e => patch(source.id,{path:e.target.value})}/>
        {source.kind === "serviceApi" && <>
          <p>Agents can send GET and JSON POST requests under this URL. A POST can change remote data.</p>
          <textarea aria-label="API guidance" placeholder="Optional API guidance or endpoint hints" disabled={disabled} value={settings.apiGuidance?.[source.id] ?? ""} onChange={e => {const value=e.target.value; setSettings(old => ({...old,apiGuidance:{...old.apiGuidance,[source.id]:value}}));}}/>
        </>}
        <Button variant="outline" disabled={disabled || !!testing || !source.path} onClick={async () => {setTesting(source.id); try {await testUrlSource(projectId,source);} finally {setTesting(null);} }}>{testing === source.id ? "Testing…" : "Test connection"}</Button>
        {lastUrlCheck(source)?.message}
      </div> : <p className="break-all text-xs text-muted-foreground">{source.kind === "file" ? "File" : "Directory"} · {source.path}</p>}
      {settings.completionAliases?.[source.kind === "file" ? `files:${source.path.includes("/") ? source.path.split("/")[0] : ""}` : source.id] && <p className="text-xs text-muted-foreground">Completion: @{settings.completionAliases[source.kind === "file" ? `files:${source.path.includes("/") ? source.path.split("/")[0] : ""}` : source.id]}:/</p>}
    </div>)}
    {files.map(path => <div key={path} className="flex items-center gap-2 text-xs"><span className="min-w-0 flex-1 break-all">{path} · to be copied</span><Button disabled={disabled} variant="ghost" onClick={() => setFiles(old => old.filter(p => p !== path))}>Remove</Button></div>)}
    <p className="text-xs text-muted-foreground">Files are copied into the project when saved. Directories stay external. Removing a file source keeps its file in the project.{filesLocked && " Resolve the legacy review or interrupted application to add files."}</p>
    {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
  </div>;
}
