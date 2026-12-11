import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import {
  closeSetup,
  mergeSetup,
  sendSetup,
  validateParent,
  type SetupDraft,
} from "@/lib/project-setup";
import { useAgentChatStore } from "@/stores/agent-chat-store";
import { toast } from "sonner";
import { getCurrentWebview, open } from "@/lib/backend/desktop-host";
import { type ProjectSettings } from "@/lib/data-sources";
import {
  createProject,
  ProjectCreationNameError,
  ProjectParentError,
  type CreationAttempt,
} from "@/lib/project-creation";
import type { TemplateCatalogItem } from "@/lib/template-catalog";

const emptySources = (): ProjectSettings => ({
  revision: 0,
  instructions: "",
  sources: [],
  connections: [],
});

export function useProjectCreation(
  template: TemplateCatalogItem | undefined,
  acceptsDrop = true,
) {
  const [purpose, setPurpose] = useState("");
  const [attachments, setAttachments] = useState<string[]>([]);
  const [sourceSettings, setSourceSettings] = useState(emptySources);
  const [projectFolder, setProjectFolder] = useState<string | null>(null);
  const [projectName, setProjectName] = useState("");
  const [projectNameError, setProjectNameError] = useState("");
  const [isCreating, setIsCreating] = useState(false);
  const [isDragOver, setIsDragOver] = useState(false);
  const attempt = useRef<CreationAttempt>({});
  const busy = useRef(false);
  const [folderError, setFolderError] = useState("");
  const [conversation, setConversation] = useState<
    { role: "You" | "Codex"; text: string }[]
  >([]);
  const [settingUp, setSettingUp] = useState(false);
  const session = useRef<string | null>(null);
  const turn = useRef<string | null>(null);
  const draft: SetupDraft = {
    projectName,
    parentDirectory: projectFolder,
    firstTask: purpose,
    settings: sourceSettings,
    files: attachments,
  };
  const latest = useRef(draft);
  useLayoutEffect(() => {
    latest.current = draft;
  });

  const disconnect = useCallback(() => {
    const id = session.current;
    session.current = null;
    turn.current = null;
    if (id) void closeSetup(id).catch(() => {});
  }, []);
  const revision = template?.source === "private" ? template.revision : null;
  useLayoutEffect(() => {
    setConversation([]);
    setSettingUp(false);
    return disconnect;
  }, [template?.id, revision, acceptsDrop, disconnect]);

  const cancelSetup = () => {
    disconnect();
    setSettingUp(false);
  };
  const askSetup = async (message: string) => {
    if (!template || turn.current || busy.current || !message.trim()) return;
    const first = !session.current;
    const sessionId = (session.current ??= crypto.randomUUID());
    const turnId = (turn.current = crypto.randomUUID());
    const base = latest.current;
    setSettingUp(true);
    setConversation((old) => [...old, { role: "You", text: message }]);
    try {
      const defaults = useAgentChatStore.getInitialState();
      const response = await sendSetup({
        sessionId,
        turnId,
        first,
        message,
        draft: base,
        model: defaults.selectedModel,
        effort: defaults.effortLevel,
        template: {
          id: template.id,
          source: template.source,
          name: template.name,
          description: template.description,
          documentClass: template.documentClass,
          mainFileName: template.mainFileName,
          packages: template.packages,
        },
      });
      if (turn.current !== turnId) return;
      const { draft: updated, reply } = mergeSetup(
        base,
        latest.current,
        response,
        [
          ...conversation
            .filter((entry) => entry.role === "You")
            .map((entry) => entry.text),
          message,
        ],
      );
      setProjectName(updated.projectName);
      setProjectNameError("");
      setProjectFolder(updated.parentDirectory);
      setPurpose(updated.firstTask);
      setAttachments(updated.files);
      setSourceSettings(updated.settings);
      setConversation((old) => [...old, { role: "Codex", text: reply }]);
    } catch (error) {
      if (turn.current !== turnId) return;
      setConversation((old) => [
        ...old,
        { role: "Codex", text: String(error) },
      ]);
      cancelSetup();
    } finally {
      if (turn.current === turnId) {
        turn.current = null;
        setSettingUp(false);
      }
    }
  };

  useEffect(() => {
    let current = true;
    setFolderError("");
    if (projectFolder)
      void validateParent(projectFolder).catch((error) => {
        if (current) setFolderError(String(error));
      });
    return () => {
      current = false;
    };
  }, [projectFolder]);

  const handleChooseFolder = useCallback(async () => {
    const selected = await open({
      directory: true,
      multiple: false,
      title: "Choose the parent folder for the new project",
    });
    if (selected) setProjectFolder(selected);
    return selected;
  }, []);

  useEffect(() => {
    if (!acceptsDrop || isCreating) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (cancelled) return;
        const { type } = event.payload;
        if (type === "enter") setIsDragOver(true);
        else if (type === "leave") setIsDragOver(false);
        else if (type === "drop") {
          setIsDragOver(false);
          const { paths } = event.payload;
          setAttachments((previous) => [...new Set([...previous, ...paths])]);
        }
      })
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [acceptsDrop, isCreating]);

  const resetCreation = useCallback(() => {
    attempt.current = {};
    setProjectFolder(null);
    setPurpose("");
    setAttachments([]);
    setSourceSettings(emptySources());
    setProjectName("");
    setProjectNameError("");
    setIsDragOver(false);
  }, []);

  const handleCreate = async (): Promise<boolean> => {
    if (!template || busy.current || turn.current) return false;
    busy.current = true;
    setIsCreating(true);
    try {
      const parentDirectory = projectFolder ?? (await handleChooseFolder());
      if (!parentDirectory) return false;
      await createProject(
        {
          template,
          parentDirectory,
          name: projectName,
          purpose,
          settings: sourceSettings,
          files: attachments,
        },
        attempt.current,
        (saved) => {
          setSourceSettings(saved);
          setAttachments([]);
        },
      );
      setProjectFolder(null);
      return true;
    } catch (error) {
      if (error instanceof ProjectCreationNameError)
        setProjectNameError(error.message);
      else if (error instanceof ProjectParentError)
        setFolderError(error.message);
      else {
        console.error("Failed to create project:", error);
        toast.error("Failed to create project", {
          description: error instanceof Error ? error.message : String(error),
        });
      }
      return false;
    } finally {
      busy.current = false;
      setIsCreating(false);
    }
  };

  return {
    conversation,
    settingUp,
    askSetup,
    cancelSetup,
    folderError,
    purpose,
    setPurpose,
    attachments,
    setAttachments,
    sourceSettings,
    setSourceSettings,
    projectFolder,
    projectName,
    setProjectName,
    projectNameError,
    setProjectNameError,
    isCreating,
    isDragOver,
    handleChooseFolder,
    handleCreate,
    resetCreation,
  };
}
