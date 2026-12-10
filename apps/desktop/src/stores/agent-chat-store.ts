import { holdReviewedPdfs } from "@/lib/chat-pdf-handoff";
import {
  useActivityStore,
  endStoppingActivity,
  beginActivity,
  proposalActivityBusy,
  startActivityTurn,
  updateActivityItem,
  finishActivityTurn,
  resetActivities,
  disconnectActivities,
} from "./activity-store";
import { repairPromptSummary } from "@/lib/repair-prompt";
import { sourcePromptText, sourceRequest } from "@/lib/source-completion";
import {
  readChatTabs,
  writeChatTabs,
  type SavedChatTabs,
} from "@/lib/chat-tabs";
import { toast } from "sonner";
import { coalescedRefresh } from "@/lib/coalesced-refresh";
import { create } from "zustand";
import { useSettingsStore } from "./settings-store";
import {
  backend,
  type AgentEvent,
  type Review,
  type Proposal,
  proposals,
} from "@/lib/backend";
import {
  resolveTexRoot,
  getCurrentPdfRootId,
  useDocumentStore,
} from "./document-store";
export interface PromptContextOverride {
  chatId?: string;
  label: string;
  filePath: string;
  selectedText: string;
  temporaryFilePaths?: string[];
  imageDataUrl?: string;
}
export interface ChatItem {
  remoteRunId?: string;
  remoteParentId?: string;
  researchKey?: string;
  remoteSource?: string;
  id: string;
  type: string;
  text: string;
  status?: string;
  phase?: "commentary" | "final_answer" | null;
  activity?: Record<string, any>;
}
export interface TabState {
  restoring?: boolean;
  mode?: "plan" | "default";
  kind?: "review";
  id: string;
  title: string;
  projectPath: string | null;
  sessionId: string | null;
  turnId: string | null;
  messages: ChatItem[];
  isStreaming: boolean;
  error: string | null;
  draft: string;
  submittedDraft?: string;
}
interface ChatState {
  restoringChats: boolean;
  tabs: TabState[];
  activeTabId: string;
  error: string | null;
  isStreaming: boolean;
  projectId: string | null;
  activeProjectPath: string | null;
  checkoutBranch: string | null;
  chatStorageKey: string | null;
  review: Review;
  proposals: Proposal[];
  decideProposal(
    action: "apply" | "discard" | "repair" | "save_review",
    paths?: string[],
  ): Promise<void>;
  locked: boolean;
  requests: AgentEvent[];
  selectedModel: string;
  effortLevel: string;
  pendingInitialProject: string | null;
  pendingInitialPrompt: string | null;
  pendingAttachments: PromptContextOverride[];
  setPendingInitialPrompt(p: string): void;
  consumePendingInitialPrompt(): string | null;
  addPendingAttachment(p: PromptContextOverride): void;
  requestPinnedContextRemoval(labels: string[]): void;
  resetForProject(root: string | null): void;
  newSession(): void;
  createTab(kind?: "review"): string;
  setActiveTab(id: string): void;
  closeTab(id: string): void;
  sendPrompt(prompt: string, context?: PromptContextOverride): Promise<void>;
  cancelExecution(): Promise<void>;
  resumeSession(id: string, title?: string): Promise<void>;
  refreshReview(): Promise<void>;
  resolveReview(path: string | string[], undo: boolean): Promise<void>;
  keepAllReview(): Promise<void>;
  reloadReview(): Promise<void>;
  respond(request: AgentEvent, result: unknown): Promise<void>;
  handleEvent(event: AgentEvent): void;
}
const tab = (): TabState => ({
  id: crypto.randomUUID(),
  title: "New Chat",
  projectPath: null,
  sessionId: null,
  turnId: null,
  messages: [],
  isStreaming: false,
  error: null,
  draft: "",
});
const first = tab();
let projectGeneration = 0;
let acceptedRevision = 0;
const acceptanceCompiles = new Set<number>();
const submissions = new Set<string>();
const reviewQueue = coalescedRefresh();
// One notification per batch, regardless of how many fragments/items arrived.
const deltas = new Map<
  string,
  {
    tabId: string;
    sessionId: string | null;
    projectId: string | null;
    item: ChatItem;
  }
>();
let deltaTimer: ReturnType<typeof setTimeout> | undefined;
function clearDeltas() {
  clearTimeout(deltaTimer);
  deltaTimer = undefined;
  deltas.clear();
}
function flushDeltas() {
  clearTimeout(deltaTimer);
  deltaTimer = undefined;
  if (!deltas.size) return;
  const batch = [...deltas.values()];
  deltas.clear();
  useAgentChatStore.setState((s) => {
    const tabs = s.tabs.map((t) => {
      const updates = batch.filter(
        (d) =>
          d.projectId === s.projectId &&
          d.tabId === t.id &&
          d.sessionId === t.sessionId,
      );
      if (!updates.length) return t;
      const messages = [...t.messages];
      for (const { item } of updates) {
        const index = messages.findIndex((m) => m.id === item.id);
        if (index < 0) messages.push(item);
        else
          messages[index] = {
            ...messages[index],
            text:
              item.remoteSource && item.type === "commandExecution"
                ? (messages[index].text + item.text).slice(-65536)
                : messages[index].text + item.text,
          };
      }
      return { ...t, messages };
    });
    return tabs.every((t, i) => t === s.tabs[i]) ? s : { tabs };
  });
}
const DEFAULT_MODEL = "gpt-6.2-sol";
const DEFAULT_EFFORT = "high";

export const useAgentChatStore = create<ChatState>((set, get) => ({
  restoringChats: false,
  tabs: [first],
  activeTabId: first.id,
  error: null,
  isStreaming: false,
  projectId: null,
  activeProjectPath: null,
  checkoutBranch: null,
  chatStorageKey: null,
  proposals: [],
  decideProposal: async (action, paths) => {
    const state = get();
    const p = activeProposal(state);
    if (!p || proposalActivityBusy(p.id)) return;
    const owner = state.tabs.find(
      (t) => t.id === p.chatId || (t.sessionId && t.sessionId === p.threadId),
    );
    const activity = beginActivity(
      {
        projectPath: state.activeProjectPath,
        chatId: owner?.id,
        proposalId: p.id,
        generation: p.generation,
      },
      action === "save_review" ? "saveReview" : action,
      { projectWide: action === "apply" || action === "save_review" },
    );
    const generation = projectGeneration;
    const held =
      action === "apply"
        ? holdReviewedPdfs(p, owner?.id ?? state.activeTabId)
        : undefined;
    let checkpointToShare: string | null = null;
    set((s) => ({
      error: null,
      tabs: s.tabs.map((t) => (t.id === owner?.id ? { ...t, error: null } : t)),
    }));
    try {
      if (
        action === "apply" &&
        p.origin === "reviewer" &&
        useDocumentStore.getState().files.some((file) => file.isDirty)
      )
        throw new Error(
          "Save your manuscript edits before accepting reviewer changes.",
        );
      const result =
        paths === undefined
          ? await proposals.operate(p, action)
          : await proposals.operate(p, action, { paths });
      if (generation !== projectGeneration) return;
      const accepted =
        (action === "apply" || action === "save_review") &&
        !result?.conflicts?.length &&
        !result?.reviewAgain;
      const revision =
        accepted && result?.sourceChanged !== false
          ? ++acceptedRevision
          : acceptedRevision;
      const currentPdf = () =>
        generation === projectGeneration && revision === acceptedRevision;
      activity.update("refreshing");
      await get().refreshReview();
      if (generation !== projectGeneration) return;
      if (result?.reviewAgain)
        toast.info(
          "The manuscript changed. Review the updated proposal before Keep.",
        );
      if (result?.historyWarning)
        toast.warning(
          `Changes applied, but history could not be saved: ${result.historyWarning}`,
        );
      if (
        action === "repair" &&
        result?.prompt &&
        get().projectId === p.projectId
      ) {
        const owner = get().tabs.find(
          (t) => t.sessionId === p.threadId || t.id === p.chatId,
        );
        if (owner) get().setActiveTab(owner.id);
        activity.update("repair");
        await get().sendPrompt(result.prompt);
      }
      if (accepted && get().projectId === p.projectId) {
        const doc = useDocumentStore.getState();
        if (!result?.historyWarning) checkpointToShare = p.projectId;
        // Report-only reviews allow manual editing while pending. Their Keep
        // must not reload and replace an unsaved editor buffer.
        if (result?.sourceChanged === false) return;
        await doc.refreshFiles();
        const {
          compileLatex,
          loadExistingPdf,
          resolveCompileTarget,
          formatCompileError,
        } = await import("@/lib/latex-compiler");
        if (!currentPdf()) return;
        const refreshed = useDocumentStore.getState();
        const target = resolveCompileTarget(
          refreshed.files.find((f) => f.id === refreshed.activeFileId)?.type ===
            "tex"
            ? refreshed.activeFileId
            : (getCurrentPdfRootId() ?? refreshed.activeFileId),
          refreshed.files,
        );
        if (target && doc.projectRoot) {
          activity.update("updatingPdf");
          if (result?.reusedBuilds?.includes(target.targetPath)) {
            const pdf =
              held?.acceptedBytes(
                target.targetPath,
                result.reusedArtifacts?.[target.targetPath],
              ) ??
              (await loadExistingPdf(doc.projectRoot, target.targetPath).catch(
                () => null,
              ));
            if (!currentPdf()) return;
            if (pdf) {
              doc.setPdfData(pdf, target.rootId);
              return;
            }
          }
          acceptanceCompiles.add(activity.id);
          doc.setIsCompiling(true);
          try {
            const pdf = await compileLatex(doc.projectRoot, target.targetPath);
            if (currentPdf())
              doc.setPdfData(
                held?.replacementBytes(target.targetPath, pdf) ?? pdf,
                target.rootId,
              );
          } catch (e) {
            if (currentPdf()) {
              doc.setPdfData(null, target.rootId);
              doc.setCompileError(formatCompileError(e), target.rootId);
            }
          } finally {
            acceptanceCompiles.delete(activity.id);
            if (generation === projectGeneration && !acceptanceCompiles.size)
              doc.setIsCompiling(false);
          }
        }
      }
    } catch (e) {
      if (generation === projectGeneration)
        set((s) => ({
          error: !owner || s.activeTabId === owner.id ? String(e) : s.error,
          tabs: s.tabs.map((t) =>
            t.id === owner?.id ? { ...t, error: String(e) } : t,
          ),
        }));
    } finally {
      held?.finish();
      activity.finish();
      if (checkpointToShare) {
        const { shareCheckpoint } = await import("@/lib/collaboration");
        shareCheckpoint(checkpointToShare);
      }
    }
  },
  review: { active: false, changes: [] },
  locked: false,
  requests: [],
  selectedModel: DEFAULT_MODEL,
  effortLevel: DEFAULT_EFFORT,
  pendingInitialProject: null,
  pendingInitialPrompt: null,
  pendingAttachments: [],
  setPendingInitialPrompt: (pendingInitialPrompt) =>
    set({
      pendingInitialPrompt,
      pendingInitialProject: useDocumentStore.getState().projectRoot,
    }),
  consumePendingInitialPrompt: () => {
    const p = get().pendingInitialPrompt;
    set({ pendingInitialPrompt: null, pendingInitialProject: null });
    return p;
  },
  addPendingAttachment: (p) =>
    set((s) => ({ pendingAttachments: [...s.pendingAttachments, p] })),
  requestPinnedContextRemoval: (labels) =>
    set((s) => ({
      pendingAttachments: s.pendingAttachments.filter(
        (p) => !labels.includes(p.label),
      ),
    })),
  resetForProject: (root) => {
    if (get().pendingInitialProject && get().pendingInitialProject !== root) {
      set({ pendingInitialPrompt: null, pendingInitialProject: null });
    }
    if (get().activeProjectPath === root) return;
    const generation = ++projectGeneration;
    acceptanceCompiles.clear();
    resetActivities();
    clearDeltas();
    const initialKey = root
      ? (localStorage.getItem(`prism-last-chat-key:${root}`) ?? root)
      : null;
    let saved = initialKey ? readChatTabs(initialKey) : null;
    const model = root
      ? localStorage.getItem(`prism-project-model:${root}`)
      : null;
    const effort = root
      ? localStorage.getItem(`prism-project-effort:${root}`)
      : null;
    // Show local drafts immediately. Discovering sessions and reading transcripts
    // can take longer, and neither operation owns the user's input.
    const initialTabs = saved?.tabs.map((item) => ({
      ...tab(),
      ...item,
      projectPath: root,
    })) ?? [tab()];
    const t =
      initialTabs.find((item) => item.id === saved?.activeTabId) ??
      initialTabs[0];
    set({
      restoringChats: !!root,
      selectedModel: model ?? saved?.selectedModel ?? DEFAULT_MODEL,
      effortLevel: effort ?? saved?.effortLevel ?? DEFAULT_EFFORT,
      tabs: initialTabs,
      activeTabId: t.id,
      activeProjectPath: root,
      checkoutBranch: null,
      chatStorageKey: initialKey === root ? null : initialKey,
      projectId: null,
      review: { active: false, changes: [] },
      proposals: [],
      locked: !!root,
      requests: [],
      error: null,
      isStreaming: false,
    });
    if (root)
      void (async () => {
        try {
          const p = await backend.projects.register(root);
          if (generation !== projectGeneration) return;
          const storageKey =
            p.checkoutBranch && p.checkoutBranch !== p.legacyBranch
              ? JSON.stringify([root, p.checkoutBranch])
              : root;
          if (storageKey !== initialKey) {
            saved = readChatTabs(storageKey);
            const restored = saved?.tabs.map((item) => ({
              ...tab(),
              ...item,
              projectPath: root,
            })) ?? [tab()];
            set({
              tabs: restored,
              activeTabId: saved?.activeTabId ?? restored[0].id,
              chatStorageKey: storageKey === root ? null : storageKey,
            });
          }
          localStorage.setItem(`prism-last-chat-key:${root}`, storageKey);
          set({ checkoutBranch: p.checkoutBranch ?? null });
          await ensureAgentEvents();
          const sessions = await backend.agent.sessions(p.id);
          const candidates =
            saved?.tabs ??
            (sessions.length
              ? [
                  {
                    id: t.id,
                    title: sessions[0].title,
                    sessionId: sessions[0].id,
                    draft: "",
                  },
                ]
              : []);
          if (generation !== projectGeneration) return;
          const current = get();
          const tabs: TabState[] = [];
          for (const candidate of candidates) {
            const local = current.tabs.find((item) => item.id === candidate.id);
            const draft = local?.draft ?? candidate.draft;
            if (
              candidate.sessionId &&
              !sessions.some((session) => session.id === candidate.sessionId)
            ) {
              // An archived thread cannot be resumed. Retain its unsent draft in a fresh chat.
              if (draft)
                tabs.push({
                  ...tab(),
                  id: candidate.id,
                  projectPath: root,
                  draft,
                });
            } else {
              tabs.push({
                ...tab(),
                ...candidate,
                draft,
                projectPath: root,
                restoring: !!candidate.sessionId,
              });
            }
          }
          if (!tabs.length)
            tabs.push({
              ...tab(),
              id: t.sessionId ? crypto.randomUUID() : t.id,
              projectPath: root,
              draft: current.tabs[0]?.draft ?? "",
            });
          const active =
            tabs.find((item) => item.id === current.activeTabId) ?? tabs[0];
          set({ tabs, activeTabId: active.id, projectId: p.id });
          // Recover ownership before enabling any new editing or agent work.
          await get().refreshReview();
          if (generation !== projectGeneration) return;
          set((s) => ({
            tabs: s.tabs.map((t) => {
              const pending = s.proposals.find(
                (p) =>
                  p.threadId === t.sessionId &&
                  ["running", "repairing"].includes(p.state),
              );
              return pending
                ? { ...t, isStreaming: true, turnId: pending.turnId ?? null }
                : t;
            }),
          }));
          const restore = async (target: TabState) => {
            if (
              generation !== projectGeneration ||
              !get().tabs.some((t) => t.id === target.id)
            )
              return;
            let messages: ChatItem[] = [],
              error: string | null = null;
            if (target.sessionId)
              try {
                const result = await backend.agent.thread(
                  p.id,
                  target.sessionId,
                  "read",
                );
                messages = (result.thread?.turns ?? []).flatMap((turn: any) =>
                  (turn.items ?? []).map((item: any) => {
                    const mapped = toItem(item);
                    return mapped.type === "proposedPlan"
                      ? { ...mapped, status: turn.status }
                      : mapped;
                  }),
                );
              } catch (e) {
                error = `Could not restore conversation: ${String(e)}`;
              }
            if (generation !== projectGeneration) return;
            set((s) => ({
              error: s.activeTabId === target.id ? error : s.error,
              tabs: s.tabs.map((t) =>
                t.id === target.id
                  ? {
                      ...t,
                      messages: [
                        ...new Map(
                          [...messages, ...t.messages].map((item) => [
                            item.id,
                            item,
                          ]),
                        ).values(),
                      ],
                      error,
                      restoring: false,
                    }
                  : t,
              ),
            }));
          };
          await restore(active);
          if (generation !== projectGeneration) return;
          set((s) => ({
            restoringChats: false,
            isStreaming: !!s.tabs.find((t) => t.id === s.activeTabId)
              ?.isStreaming,
          }));
          const remaining = tabs.filter((t) => t.id !== active.id);
          while (remaining.length && generation === projectGeneration) {
            // A newly selected tab moves ahead of other queued transcripts.
            remaining.sort(
              (a, b) =>
                Number(b.id === get().activeTabId) -
                Number(a.id === get().activeTabId),
            );
            await Promise.all(remaining.splice(0, 2).map(restore));
          }
        } catch (e) {
          if (generation === projectGeneration)
            set({
              restoringChats: false,
              error: `Could not restore chats: ${String(e)}`,
            });
        }
      })();
  },
  createTab: (kind) => {
    if (get().restoringChats) return get().activeTabId;
    const t = tab();
    if (kind === "review") {
      t.kind = kind;
      t.title = "Manuscript";
    }
    set((s) => ({
      tabs: [...s.tabs, t],
      activeTabId: t.id,
      error: null,
      isStreaming: false,
    }));
    return t.id;
  },
  newSession: () => {
    get().createTab();
  },
  setActiveTab: (id) => {
    const t = get().tabs.find((t) => t.id === id);
    if (t)
      set({
        activeTabId: id,
        error: t.error,
        isStreaming: t.isStreaming,
      });
  },
  closeTab: (id) => {
    if (get().restoringChats) return;
    if (get().tabs.find((t) => t.id === id)?.isStreaming) return;
    let tabs = get().tabs.filter((t) => t.id !== id);
    if (!tabs.length) tabs = [tab()];
    set({
      tabs,
      activeTabId: tabs[0].id,
      error: tabs[0].error,
      isStreaming: tabs[0].isStreaming,
    });
  },
  refreshReview: async () => {
    const id = get().projectId;
    if (!id) return;
    return reviewQueue(id, async () => {
      if (get().projectId !== id) return;
      const [review, pending] = await Promise.all([
        backend.review.get(id),
        proposals.list(id),
      ]);
      if (get().projectId !== id) return;
      set((s) => ({
        review,
        proposals: pending,
        tabs: s.tabs.map((t) =>
          t.kind === "review"
            ? t
            : pending.some(
                  (p) =>
                    p.projectId === id &&
                    p.origin === "reviewer" &&
                    p.state !== "original" &&
                    (p.chatId === t.id ||
                      (!!t.sessionId && p.threadId === t.sessionId)),
                )
              ? { ...t, kind: "review" as const }
              : t,
        ),
        locked:
          review.active ||
          review.changes.length > 0 ||
          pending.some((p) => p.blocksEditing !== false) ||
          s.tabs.some((t) => t.isStreaming),
      }));
    });
  },
  reloadReview: async () => {
    const id = get().projectId;
    if (!id || get().review.active) return;
    try {
      const review = await backend.review.refresh(id);
      if (get().projectId !== id) return;
      set({
        review,
        locked:
          review.active ||
          review.changes.length > 0 ||
          get().proposals.some((p) => p.blocksEditing !== false) ||
          get().tabs.some((t) => t.isStreaming),
        error: null,
      });
      await useDocumentStore.getState().refreshFiles();
    } catch (error) {
      if (get().projectId === id) set({ error: String(error) });
    }
  },
  keepAllReview: async () => {
    const review = get().review;
    if (review.active) return;
    await get().resolveReview(
      review.changes.map((change) => change.path),
      false,
    );
  },
  resolveReview: async (path, undo) => {
    const id = get().projectId;
    const paths = Array.isArray(path) ? path : [path];
    if (!id || !paths.length) return;
    set({ error: null });
    const activity = beginActivity(
      { projectPath: get().activeProjectPath },
      undo ? "discard" : "apply",
      { projectWide: true },
    );
    try {
      const result = await backend.review.resolveBatch(
        id,
        paths,
        undo,
        get().review.revision,
      );
      if (result.historyWarning && get().projectId === id) {
        toast.warning(
          `Changes kept, but history could not be saved: ${result.historyWarning}`,
        );
      }
      await get().refreshReview();
      if (
        get().projectId !== id ||
        useDocumentStore.getState().projectId !== id
      )
        return;
      activity.update("refreshing");
      await useDocumentStore.getState().refreshFiles();
      // Keep refreshes the ordinary preview even with Auto off or other files pending.
      // Partial Undo still uses the rebuilt visual artifact until review is complete.
      if ((!undo || !get().locked) && get().projectId === id) {
        const doc = useDocumentStore.getState();
        const { compileLatex, resolveCompileTarget, formatCompileError } =
          await import("@/lib/latex-compiler");
        if (useDocumentStore.getState().projectId !== id || get().review.active)
          return;
        const target = resolveCompileTarget(
          getCurrentPdfRootId() ?? doc.activeFileId,
          doc.files,
        );
        if (target && doc.projectRoot) {
          activity.update("updatingPdf");
          doc.setIsCompiling(true);
          try {
            const pdf = await compileLatex(doc.projectRoot, target.targetPath);
            if (useDocumentStore.getState().projectId === id)
              doc.setPdfData(pdf, target.rootId);
          } catch (error) {
            if (useDocumentStore.getState().projectId === id)
              doc.setCompileError(formatCompileError(error), target.rootId);
          } finally {
            if (useDocumentStore.getState().projectId === id)
              doc.setIsCompiling(false);
          }
        } else {
          doc.setPdfData(null);
        }
      }
    } catch (e) {
      if (get().projectId === id) {
        // Reflect any decisions already saved before a batch failed.
        await get()
          .refreshReview()
          .catch(() => {});
        if (get().projectId === id) set({ error: String(e) });
      }
    } finally {
      activity.finish();
    }
  },
  sendPrompt: async (prompt, context) => {
    const state = get();
    const t = state.tabs.find((t) => t.id === state.activeTabId);
    if (state.restoringChats || !t || t.restoring || submissions.has(t.id))
      return;
    const generation = projectGeneration;
    const activity = beginActivity(
      { projectPath: state.activeProjectPath, chatId: t.id },
      "preparing",
    );
    const clearedDraft = t.draft === prompt && prompt.length > 0;
    const messageId = `pending-user-${crypto.randomUUID()}`;
    let accepted = false;
    let settled = false;
    let reserved = true;
    submissions.add(t.id);
    const release = () => {
      if (reserved) submissions.delete(t.id);
      reserved = false;
    };
    const settleDraft = () => {
      if (settled || !clearedDraft) return;
      settled = true;
      if (generation !== projectGeneration) return;
      set((s) => ({
        tabs: s.tabs.map((x) => {
          if (x.id !== t.id) return x;
          if (accepted) return { ...x, submittedDraft: undefined };
          const messages = x.messages.map((m) =>
            m.id === messageId ? { ...m, status: "failed" } : m,
          );
          // A newer draft belongs to the user. Keep the failed prompt in history
          // instead of overwriting it; Up can recall it once the composer is empty.
          if (x.draft && !messages.some((m) => m.id === messageId)) {
            messages.push({
              id: messageId,
              type: "userMessage",
              text: prompt,
              status: "failed",
            });
          }
          return {
            ...x,
            submittedDraft: undefined,
            draft: x.draft || prompt,
            messages,
          };
        }),
      }));
    };
    if (clearedDraft) {
      set((s) => ({
        tabs: s.tabs.map((x) =>
          x.id === t.id ? { ...x, draft: "", submittedDraft: prompt } : x,
        ),
      }));
    }
    try {
      try {
        await ensureAgentEvents();
      } catch (e) {
        if (generation !== projectGeneration) return;
        set((s) => ({
          error: s.activeTabId === t.id ? String(e) : s.error,
          tabs: s.tabs.map((x) =>
            x.id === t.id ? { ...x, error: String(e) } : x,
          ),
        }));
        return;
      }
      if (generation !== projectGeneration || get().activeTabId !== t.id)
        return;
      if (state.projectId && /(^|[\s(])@[A-Za-z0-9_-]+:/.test(prompt)) {
        try {
          await sourceRequest(state.projectId, t.id, "source_reference_check", {
            prompt,
          });
        } catch (e) {
          if (generation === projectGeneration)
            set((s) => ({
              error: s.activeTabId === t.id ? String(e) : s.error,
              tabs: s.tabs.map((x) =>
                x.id === t.id ? { ...x, error: String(e) } : x,
              ),
            }));
          return;
        }
        if (
          generation !== projectGeneration ||
          get().projectId !== state.projectId ||
          get().activeTabId !== t.id
        )
          return;
        const current = get().tabs.find((x) => x.id === t.id);
        if (
          !current ||
          current.turnId !== t.turnId ||
          current.isStreaming !== t.isStreaming ||
          current.sessionId !== t.sessionId
        ) {
          set({
            error:
              "This chat changed while checking references. Send the prompt again.",
          });
          return;
        }
      }
      if (t.isStreaming) {
        if (state.projectId && t.sessionId && t.turnId)
          try {
            activity.update("steering");
            await backend.agent.control(
              state.projectId,
              t.sessionId,
              t.turnId,
              context
                ? `[${context.label}; project file: ${context.filePath}]\n${context.selectedText}\n\n${prompt}`
                : prompt,
            );
            accepted = true;
            settleDraft();
          } catch (e) {
            if (generation === projectGeneration)
              set((s) => ({
                error: s.activeTabId === t.id ? String(e) : s.error,
                tabs: s.tabs.map((x) =>
                  x.id === t.id ? { ...x, error: String(e) } : x,
                ),
              }));
          }
        return;
      }
      if (state.review.active || state.review.changes.length) {
        set({
          error:
            "Resolve the legacy project review before starting a proposal.",
        });
        return;
      }
      const doc = useDocumentStore.getState();
      if (!doc.projectRoot) {
        set({ error: "Open a project first" });
        return;
      }
      try {
        await doc.saveAllFiles();
        if (generation !== projectGeneration) return;
        if (useDocumentStore.getState().files.some((f) => f.isDirty))
          throw new Error(
            "Save failed. Resolve unsaved files before running Codex.",
          );
        const project = await backend.projects.register(doc.projectRoot);
        if (generation !== projectGeneration) return;
        set({ projectId: project.id });
        await get().refreshReview();
        if (generation !== projectGeneration) return;
        if (get().review.active)
          throw new Error("This project has an active turn.");
        const active = doc.files.find((f) => f.id === doc.activeFileId);
        const attachments = [
          ...state.pendingAttachments.filter(
            (a) => !a.chatId || a.chatId === t.id,
          ),
          ...(context ? [context] : []),
        ];
        const text = [
          active ? `[Open file: ${active.relativePath}]` : "",
          ...attachments.map(
            (a) =>
              `[${a.label}; project file: ${a.filePath}]\n${a.selectedText}`,
          ),
          prompt,
        ]
          .filter(Boolean)
          .join("\n\n");
        set((s) => ({
          locked: true,
          isStreaming: s.activeTabId === t.id ? true : s.isStreaming,
          error: null,
          pendingAttachments: s.pendingAttachments.filter(
            (a) => a.chatId && a.chatId !== t.id,
          ),
          tabs: s.tabs.map((x) =>
            x.id === t.id
              ? {
                  ...x,
                  isStreaming: true,
                  error: null,
                  title:
                    x.sessionId || x.kind === "review"
                      ? x.title
                      : prompt.slice(0, 70),
                  messages: [
                    ...x.messages,
                    {
                      id: messageId,
                      type: "userMessage",
                      text: prompt,
                    },
                  ],
                  projectPath: doc.projectRoot,
                }
              : x,
          ),
        }));
        activity.update("starting");
        const result = await backend.agent.send(
          project.id,
          t.sessionId,
          text,
          state.selectedModel,
          state.effortLevel,
          attachments.flatMap((a) => (a.imageDataUrl ? [a.imageDataUrl] : [])),
          useSettingsStore.getState().visualChangeReports
            ? doc.files.find(
                (f) =>
                  f.id ===
                  (active?.type === "tex"
                    ? resolveTexRoot(active.id, doc.files)
                    : getCurrentPdfRootId()),
              )?.relativePath
            : undefined,
          prompt,
          t.id,
          t.mode ?? "default",
          ...(state.checkoutBranch ? ([state.checkoutBranch] as const) : []),
        );
        accepted = true;
        settleDraft();
        if (generation !== projectGeneration) return;
        if (get().tabs.find((x) => x.id === t.id)?.isStreaming)
          startActivityTurn(
            { projectPath: state.activeProjectPath, chatId: t.id },
            result.turn.id,
          );
        set((s) => ({
          tabs: s.tabs.map((x) =>
            x.id === t.id
              ? { ...x, sessionId: result.threadId, turnId: result.turn.id }
              : x,
          ),
        }));
      } catch (e) {
        settleDraft();
        release();
        if (generation !== projectGeneration) return;
        const failedTurn = get().tabs.find((x) => x.id === t.id)?.turnId;
        if (failedTurn) finishActivityTurn(t.id, failedTurn);
        endStoppingActivity(t.id);
        set((s) => ({
          isStreaming: s.activeTabId === t.id ? false : s.isStreaming,
          error: s.activeTabId === t.id ? String(e) : s.error,
          tabs: s.tabs.map((x) =>
            x.id === t.id ? { ...x, isStreaming: false, error: String(e) } : x,
          ),
        }));
        try {
          await get().refreshReview();
        } catch {}
        return;
      } finally {
        release();
      }
      activity.finish();
      // Refresh after releasing the submission guard so steering stays available.
      try {
        await get().refreshReview();
      } catch (e) {
        set((s) => ({
          error: s.activeTabId === t.id ? String(e) : s.error,
          tabs: s.tabs.map((x) =>
            x.id === t.id ? { ...x, error: String(e) } : x,
          ),
        }));
      }
    } finally {
      activity.finish();
      settleDraft();
      release();
    }
  },
  cancelExecution: async () => {
    const s = get();
    const t = s.tabs.find((t) => t.id === s.activeTabId);
    if (!s.projectId || !t?.sessionId || !t.turnId) return;
    if (
      useActivityStore
        .getState()
        .operations.some((o) => o.chatId === t.id && o.kind === "stopping")
    )
      return;
    const generation = projectGeneration;
    const activity = beginActivity(
      { projectPath: s.activeProjectPath, chatId: t.id },
      "stopping",
    );
    // Acknowledgement does not mean the turn has stopped. Lifecycle events clear this.
    try {
      await backend.agent.control(s.projectId, t.sessionId, t.turnId);
    } catch (e) {
      activity.finish();
      if (
        generation === projectGeneration &&
        get().tabs.find((x) => x.id === t.id)?.turnId === t.turnId
      )
        set((current) => ({
          error: current.activeTabId === t.id ? String(e) : current.error,
          tabs: current.tabs.map((x) =>
            x.id === t.id ? { ...x, error: String(e) } : x,
          ),
        }));
    }
  },
  resumeSession: async (id, title) => {
    if (get().restoringChats) return;
    const activity = beginActivity(
      { projectPath: get().activeProjectPath },
      "restoring",
    );
    try {
      await ensureAgentEvents();
      const root = useDocumentStore.getState().projectRoot;
      if (!root) return;
      const existing = get().tabs.find((t) => t.sessionId === id);
      if (existing) {
        get().setActiveTab(existing.id);
        return;
      }
      const p = await backend.projects.register(root);
      const result = await backend.agent.thread(p.id, id, "read");
      const t = tab();
      t.sessionId = id;
      t.title = title || "Chat";
      t.projectPath = root;
      t.messages = (result.thread?.turns ?? []).flatMap((turn: any) =>
        (turn.items ?? []).map((item: any) => {
          const mapped = toItem(item);
          return mapped.type === "proposedPlan"
            ? { ...mapped, status: turn.status }
            : mapped;
        }),
      );
      set((s) => ({
        projectId: p.id,
        tabs: [...s.tabs, t],
        activeTabId: t.id,
        error: null,
        isStreaming: false,
      }));
      await get().refreshReview();
      const pending = get().proposals.find(
        (p) => p.threadId === id && ["running", "repairing"].includes(p.state),
      );
      if (pending)
        set((s) => ({
          tabs: s.tabs.map((x) =>
            x.id === t.id
              ? { ...x, isStreaming: true, turnId: pending.turnId ?? null }
              : x,
          ),
          isStreaming: s.activeTabId === t.id || s.isStreaming,
        }));
    } finally {
      activity.finish();
    }
  },
  respond: async (r, result) => {
    if (r.id === undefined) return;
    try {
      await backend.agent.respond(r.id, result);
      set((s) => ({ requests: s.requests.filter((x) => x.id !== r.id) }));
    } catch (e) {
      set({ error: String(e) });
    }
  },
  handleEvent: (e) => {
    // Finish buffered text before lifecycle events replace items or end a turn.
    const p = e.params ?? {};
    const remoteOutput =
      p.remoteSource && e.method === "item/commandExecution/outputDelta";
    if (!e.method.endsWith("/delta") && !remoteOutput) flushDeltas();
    if (e.method === "prism/proposal" && p.projectId === get().projectId) {
      void get().refreshReview();
      return;
    }
    if (e.method === "prism/connecting") {
      useActivityStore.setState({ connecting: p.active === true });
      return;
    }
    if (e.method === "connection/closed") {
      disconnectActivities();
      set((s) => ({
        isStreaming: false,
        error:
          "Codex disconnected. Reconnect and resume the session; the prompt was not retried.",
        requests: [],
        tabs: s.tabs.map((t) => ({ ...t, isStreaming: false })),
      }));
      void get().refreshReview();
      return;
    }
    if (e.method === "prism/session" && p.projectId === get().projectId) {
      set((s) => ({
        tabs: s.tabs.map((t) =>
          t.id === p.chatId ? { ...t, sessionId: p.threadId } : t,
        ),
      }));
      return;
    }
    if (e.method === "serverRequest/resolved") {
      set((s) => ({
        requests: s.requests.filter((r) => r.id !== p.requestId),
      }));
      return;
    }
    if (e.method === "prism/unsupportedRequest") {
      set({ error: `Codex requested an unsupported interaction: ${p.method}` });
      return;
    }
    const t = get().tabs.find((t) => t.sessionId === p.threadId);
    if (!t) return;
    if (
      p.remoteSource &&
      (p.projectId !== get().projectId || (p.turnId && t.turnId !== p.turnId))
    )
      return;
    if (e.id !== undefined) {
      set((s) => ({
        requests: [...s.requests.filter((r) => r.id !== e.id), e],
      }));
      return;
    }
    if (e.method === "turn/started") {
      endStoppingActivity(t.id);
      startActivityTurn(
        { projectPath: get().activeProjectPath, chatId: t.id },
        p.turn.id,
      );
      set((s) => ({
        tabs: s.tabs.map((x) =>
          x.id === t.id ? { ...x, turnId: p.turn.id, isStreaming: true } : x,
        ),
      }));
    }
    if (e.method === "item/started" || e.method === "item/completed") {
      const item = toItem(p.item);
      if (t.isStreaming && t.turnId && (!p.turnId || p.turnId === t.turnId)) {
        startActivityTurn(
          { projectPath: get().activeProjectPath, chatId: t.id },
          t.turnId,
        );
        updateActivityItem(t.id, t.turnId, item, e.method === "item/started");
      }
      set((s) => ({
        tabs: s.tabs.map((x) =>
          x.id === t.id
            ? {
                ...x,
                messages: reconcileItem(x.messages, item),
              }
            : x,
        ),
      }));
    }
    if (e.method.endsWith("/delta") || remoteOutput) {
      const type =
        e.method === "item/plan/delta"
          ? "proposedPlan"
          : e.method.includes("reasoning")
            ? "reasoning"
            : e.method.includes("command")
              ? "commandExecution"
              : "agentMessage";
      const key = JSON.stringify([t.id, p.itemId]);
      const buffered = deltas.get(key);
      if (buffered) {
        buffered.item.text += p.delta ?? "";
        if (remoteOutput) buffered.item.text = buffered.item.text.slice(-65536);
      } else
        deltas.set(key, {
          tabId: t.id,
          sessionId: t.sessionId,
          projectId: get().projectId,
          item: {
            id: p.itemId,
            type,
            text: p.delta ?? "",
            remoteSource: p.remoteSource,
          },
        });
      deltaTimer ??= setTimeout(flushDeltas, 32);
    }
    if (e.method === "turn/plan/updated") {
      const item = {
        id: `plan-${p.turnId}`,
        type: "plan",
        text: (p.plan ?? [])
          .map((s: any) => `${s.status}: ${s.step}`)
          .join("\n"),
      };
      set((s) => ({
        tabs: s.tabs.map((x) =>
          x.id === t.id
            ? {
                ...x,
                messages: reconcileItem(x.messages, item),
              }
            : x,
        ),
      }));
    }
    if (e.method === "turn/completed") {
      const completedTurn = p.turn.id ?? t.turnId;
      if (t.turnId && completedTurn !== t.turnId) return;
      if (completedTurn) finishActivityTurn(t.id, completedTurn);
      endStoppingActivity(t.id);
      const activity = beginActivity(
        { projectPath: get().activeProjectPath, chatId: t.id },
        "reviewing",
      );
      const generation = projectGeneration;
      const error = p.turn.error?.message ?? null;
      set((s) => ({
        isStreaming: s.activeTabId === t.id ? false : s.isStreaming,
        error: s.activeTabId === t.id ? error : s.error,
        requests: s.requests.filter((r) => r.params?.threadId !== p.threadId),
        tabs: s.tabs.map((x) =>
          x.id === t.id
            ? {
                ...x,
                isStreaming: false,
                error,
                messages: x.messages.map((m) =>
                  m.type === "proposedPlan" && m.status !== "completed"
                    ? {
                        ...m,
                        status:
                          p.turn.status ?? (error ? "failed" : "completed"),
                      }
                    : m,
                ),
              }
            : x,
        ),
      }));
      void get()
        .refreshReview()
        .then(async () => {
          if (generation !== projectGeneration) return;
          const doc = useDocumentStore.getState();
          await doc.refreshFiles();
        })
        .catch((e) => {
          if (generation === projectGeneration) set({ error: String(e) });
        })
        .finally(() => activity.finish());
    }
  },
}));
function toItem(item: any): ChatItem {
  const text =
    item.text ??
    item.aggregatedOutput ??
    item.command ??
    item.content?.map((x: any) => x.text ?? "").join("\n") ??
    JSON.stringify(item.changes ?? item.summary ?? item, null, 2);
  return {
    id: item.id,
    ...(item.remoteSource
      ? {
          remoteSource: item.remoteSource,
          remoteRunId: item.remoteRunId,
          remoteParentId: item.remoteParentId,
        }
      : {}),
    ...(item.researchKey ? { researchKey: item.researchKey } : {}),
    type: item.type === "plan" ? "proposedPlan" : item.type,
    status: item.status,
    ...(item.phase != null ? { phase: item.phase } : {}),
    ...(!["agentMessage", "userMessage", "reasoning"].includes(item.type)
      ? { activity: item }
      : {}),
    text:
      item.type === "userMessage"
        ? repairPromptSummary(sourcePromptText(text))
        : text,
  };
}
let subscription: Promise<void> | null = null;
export function ensureAgentEvents() {
  return (subscription ??= (async () => {
    await backend.agent.subscribe((e) =>
      useAgentChatStore.getState().handleEvent(e),
    );
    await backend.review.subscribe((id) => {
      if (useAgentChatStore.getState().projectId === id)
        void useAgentChatStore.getState().refreshReview();
    });
  })().catch((e) => {
    subscription = null;
    throw e;
  }));
}

function reconcileItem(messages: ChatItem[], item: ChatItem): ChatItem[] {
  const previous =
    messages.find((m) => m.id === item.id) ??
    (item.type === "userMessage"
      ? messages.find((m) => m.id.startsWith("pending-user-"))
      : undefined);
  const normalized =
    item.type === "userMessage" && previous
      ? { ...item, text: previous.text }
      : item;
  // Keep the relative order of concurrent calls as their completion events arrive.
  if (previous && (item.researchKey || item.remoteRunId)) {
    return messages.map((m) =>
      m.id === item.id
        ? {
            ...previous,
            ...item,
            remoteParentId: item.remoteParentId ?? previous.remoteParentId,
          }
        : m,
    );
  }
  return [
    ...messages.filter((m) => m.id !== item.id && m.id !== previous?.id),
    normalized,
  ];
}

export function activeProposal(
  state: Pick<ChatState, "tabs" | "activeTabId" | "proposals">,
): Proposal | undefined {
  const session = state.tabs.find((t) => t.id === state.activeTabId)?.sessionId;
  return state.proposals.find(
    (p) =>
      ((session && p.threadId === session) || p.chatId === state.activeTabId) &&
      p.state !== "original",
  );
}

// Drafts remain synchronous in memory. Defer only browser storage: writing it in
// an input handler blocks text painting, and streaming messages need no save.
let queuedTabs: { root: string; saved: SavedChatTabs } | null = null;
let draftSaveTimer: ReturnType<typeof setTimeout> | undefined;
let draftMaxWaitTimer: ReturnType<typeof setTimeout> | undefined;
const savedDraft = (t: TabState) => t.draft || t.submittedDraft || "";
function chatTabsSnapshot(state: ChatState) {
  if (!state.activeProjectPath) return null;
  // Before registration, only persist real work. An empty placeholder must
  // never displace the newest session lookup on a project's first opening.
  if (
    !state.projectId &&
    (!state.restoringChats || !state.tabs.some((t) => t.projectPath || t.draft))
  )
    return null;
  return {
    root: state.chatStorageKey ?? state.activeProjectPath,
    saved: {
      activeTabId: state.activeTabId,
      selectedModel: state.selectedModel,
      effortLevel: state.effortLevel,
      tabs: state.tabs.map((t) => ({
        id: t.id,
        title: t.title,
        sessionId: t.sessionId,
        draft: savedDraft(t),
        mode: t.mode,
        kind: t.kind,
      })),
    },
  };
}
function clearDraftSaveTimers() {
  clearTimeout(draftSaveTimer);
  clearTimeout(draftMaxWaitTimer);
  draftSaveTimer = draftMaxWaitTimer = undefined;
}
function flushQueuedChatTabs() {
  clearDraftSaveTimers();
  const queued = queuedTabs;
  queuedTabs = null;
  if (queued) writeChatTabs(queued.root, queued.saved);
}
function tryFlushQueuedChatTabs() {
  try {
    flushQueuedChatTabs();
  } catch {
    /* Explicit saves report storage failures. */
  }
}
// Called before installing an update as well as by normal identity/preferences saves.
export function persistChatTabs() {
  clearDraftSaveTimers();
  queuedTabs = chatTabsSnapshot(useAgentChatStore.getState()) ?? queuedTabs;
  flushQueuedChatTabs();
}
useAgentChatStore.subscribe((state, previous) => {
  const ownerChanged =
    state.chatStorageKey !== previous.chatStorageKey ||
    state.activeProjectPath !== previous.activeProjectPath ||
    state.projectId !== previous.projectId;
  // A pending draft belongs to its old project even after navigation.
  if (ownerChanged) tryFlushQueuedChatTabs();
  if (state.activeProjectPath && state.projectId && !ownerChanged) {
    try {
      if (state.selectedModel !== previous.selectedModel)
        localStorage.setItem(
          `prism-project-model:${state.activeProjectPath}`,
          state.selectedModel,
        );
      if (state.effortLevel !== previous.effortLevel)
        localStorage.setItem(
          `prism-project-effort:${state.activeProjectPath}`,
          state.effortLevel,
        );
    } catch {
      /* Storage may be unavailable. */
    }
  }
  const metadataChanged =
    ownerChanged ||
    state.restoringChats !== previous.restoringChats ||
    state.selectedModel !== previous.selectedModel ||
    state.effortLevel !== previous.effortLevel ||
    state.tabs.length !== previous.tabs.length ||
    state.tabs.some((t, i) => {
      const old = previous.tabs[i];
      return (
        t.id !== old.id ||
        t.title !== old.title ||
        t.sessionId !== old.sessionId ||
        t.mode !== old.mode ||
        t.kind !== old.kind ||
        t.submittedDraft !== old.submittedDraft
      );
    });
  if (metadataChanged) {
    try {
      persistChatTabs();
    } catch {
      /* Automatic persistence is best effort. */
    }
    return;
  }
  if (
    state.activeTabId === previous.activeTabId &&
    (state.tabs === previous.tabs ||
      !state.tabs.some(
        (t, i) => savedDraft(t) !== savedDraft(previous.tabs[i]),
      ))
  )
    return;
  const snapshot = chatTabsSnapshot(state);
  if (!snapshot) return;
  queuedTabs = snapshot;
  clearTimeout(draftSaveTimer);
  draftSaveTimer = setTimeout(tryFlushQueuedChatTabs, 250);
  // Keep autosaving during continuous typing, without doing work on every key.
  draftMaxWaitTimer ??= setTimeout(tryFlushQueuedChatTabs, 1000);
});
if (typeof window !== "undefined") {
  window.addEventListener("pagehide", tryFlushQueuedChatTabs);
  window.addEventListener("beforeunload", tryFlushQueuedChatTabs);
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") tryFlushQueuedChatTabs();
  });
}
