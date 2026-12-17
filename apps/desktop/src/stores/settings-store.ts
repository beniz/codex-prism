import { migrateStorageKey } from "@/lib/legacy-storage";
import { create } from "zustand";
import { persist } from "zustand/middleware";

interface SettingsState {
  autoReviewApprovals: boolean;
  setAutoReviewApprovals: (enabled: boolean) => void;
  incrementalCompilation: boolean;
  setIncrementalCompilation: (enabled: boolean) => void;
  autoRecompile: boolean;
  setAutoRecompile: (enabled: boolean) => void;
  visualChangeReports: boolean;
  setVisualChangeReports: (enabled: boolean) => void;
  mathPreview: boolean;
  setMathPreview: (enabled: boolean) => void;
  vimMode: boolean;
  setVimMode: (enabled: boolean) => void;
  editorFontSize: number;
  setEditorFontSize: (size: number) => void;
}

export const useSettingsStore = create<SettingsState>()(
  persist(
    (set) => ({
      autoReviewApprovals: true,
      setAutoReviewApprovals: (enabled) => set({ autoReviewApprovals: enabled }),
      incrementalCompilation: true,
      setIncrementalCompilation: (enabled) => set({ incrementalCompilation: enabled }),
      autoRecompile: false,
      setAutoRecompile: (enabled) => set({ autoRecompile: enabled }),
      visualChangeReports: false,
      setVisualChangeReports: (enabled) =>
        set({ visualChangeReports: enabled }),
      mathPreview: true,
      setMathPreview: (enabled) => set({ mathPreview: enabled }),
      vimMode: false,
      setVimMode: (enabled) => set({ vimMode: enabled }),
      editorFontSize: 14,
      setEditorFontSize: (size) =>
        set({ editorFontSize: normalizeFontSize(size) }),
    }),
    {
      name: migrateStorageKey("codex-prism-settings"),
      version: 1,
      migrate: (persisted) => settingsPreferences(persisted),
      merge: (persisted, current) => ({
        ...current,
        ...settingsPreferences(persisted),
      }),
      partialize: ({
        autoReviewApprovals,
        incrementalCompilation,
        autoRecompile,
        visualChangeReports,
        mathPreview,
        vimMode,
        editorFontSize,
      }) => ({
        autoReviewApprovals,
        incrementalCompilation,
        autoRecompile,
        visualChangeReports,
        mathPreview,
        vimMode,
        editorFontSize,
      }),
    },
  ),
);

function normalizeFontSize(size: unknown): number {
  return typeof size === "number" && Number.isFinite(size)
    ? Math.max(10, Math.min(32, Math.round(size)))
    : 14;
}

/** Whitelist preferences so removed backend fields cannot return through hydration. */
export function settingsPreferences(value: unknown) {
  const state = (value ?? {}) as Record<string, unknown>;
  return {
    autoReviewApprovals: state.autoReviewApprovals !== false,
    incrementalCompilation: state.incrementalCompilation !== false,
    autoRecompile: state.autoRecompile === true,
    visualChangeReports: state.visualChangeReports === true,
    mathPreview: state.mathPreview !== false,
    vimMode: state.vimMode === true,
    editorFontSize: normalizeFontSize(state.editorFontSize),
  };
}

// A separate key lets open windows share this preference without overwriting
// one another's editor, compiler, or approval settings.
const CHAT_FONT_KEY = "codex-prism-chat-font-size";

function readChatFontSize() {
  const saved = localStorage.getItem(CHAT_FONT_KEY);
  return normalizeFontSize(saved?.trim() ? Number(saved) : undefined);
}

export const useChatFontStore = create<{
  chatFontSize: number;
  showFontSize: boolean;
  setChatFontSize: (size: number) => void;
}>((set) => ({
  chatFontSize: readChatFontSize(),
  showFontSize: false,
  setChatFontSize(size) {
    const chatFontSize = normalizeFontSize(size);
    localStorage.setItem(CHAT_FONT_KEY, String(chatFontSize));
    set({ chatFontSize });
  },
}));

export function syncChatFontAcrossWindows() {
  // Read the latest value even when an older storage event was queued.
  const refresh = () => {
    const chatFontSize = readChatFontSize();
    if (chatFontSize !== useChatFontStore.getState().chatFontSize)
      useChatFontStore.setState({ chatFontSize });
  };
  const onStorage = (event: StorageEvent) => {
    if (event.key === CHAT_FONT_KEY || event.key === null) refresh();
  };
  window.addEventListener("storage", onStorage);
  window.addEventListener("focus", refresh);
  refresh();
  return () => {
    window.removeEventListener("storage", onStorage);
    window.removeEventListener("focus", refresh);
  };
}
