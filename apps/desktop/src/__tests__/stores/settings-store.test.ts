import { beforeEach, expect, it } from "vitest";
import { syncChatFontAcrossWindows, useChatFontStore, useSettingsStore } from "@/stores/settings-store";
beforeEach(() => localStorage.clear());
for (const compilerBackend of ["tectonic", "texlive"]) {
  it(`migrates ${compilerBackend} without losing preferences`, async () => {
    localStorage.setItem(
      "codex-prism-settings",
      JSON.stringify({
        version: 0,
        state: { compilerBackend, autoRecompile: true, vimMode: true },
      }),
    );
    await useSettingsStore.persist.rehydrate();
    expect(useSettingsStore.getState()).toMatchObject({
      autoRecompile: true,
      vimMode: true,
    });
    expect(useSettingsStore.getState()).not.toHaveProperty("compilerBackend");
    const saved = JSON.parse(localStorage.getItem("codex-prism-settings")!);
    expect(saved.version).toBe(1);
    expect(saved.state).toEqual({
      autoReviewApprovals: true,
      incrementalCompilation: true,
      autoRecompile: true,
      vimMode: true,
      mathPreview: true,
      editorFontSize: 14,
      visualChangeReports: false,
    });
  });
}

it("restores the editor font size from saved preferences", async () => {
  useSettingsStore.getState().setEditorFontSize(20);
  const saved = localStorage.getItem("codex-prism-settings")!;
  useSettingsStore.setState({ editorFontSize: 14 });
  localStorage.setItem("codex-prism-settings", saved);
  await useSettingsStore.persist.rehydrate();
  expect(useSettingsStore.getState().editorFontSize).toBe(20);
});

it("remembers disabled visual change reports across sessions", async () => {
  useSettingsStore.getState().setVisualChangeReports(false);
  const saved = localStorage.getItem("codex-prism-settings")!;
  useSettingsStore.setState({ visualChangeReports: true });
  localStorage.setItem("codex-prism-settings", saved);
  await useSettingsStore.persist.rehydrate();
  expect(useSettingsStore.getState().visualChangeReports).toBe(false);
});

 it("remembers disabled incremental compilation across sessions", async () => {
  useSettingsStore.getState().setIncrementalCompilation(false);
  const saved = localStorage.getItem("codex-prism-settings")!;
  useSettingsStore.setState({ incrementalCompilation: true });
  localStorage.setItem("codex-prism-settings", saved);
  await useSettingsStore.persist.rehydrate();
  expect(useSettingsStore.getState().incrementalCompilation).toBe(false);
});

it("remembers Ask me across sessions", async () => {
  useSettingsStore.getState().setAutoReviewApprovals(false);
  const saved = localStorage.getItem("codex-prism-settings")!;
  useSettingsStore.setState({ autoReviewApprovals: true });
  localStorage.setItem("codex-prism-settings", saved);
  await useSettingsStore.persist.rehydrate();
  expect(useSettingsStore.getState().autoReviewApprovals).toBe(false);
});

it("remembers disabled math previews across sessions", async () => {
  useSettingsStore.getState().setMathPreview(false);
  const saved = localStorage.getItem("codex-prism-settings")!;
  useSettingsStore.setState({mathPreview:true});
  localStorage.setItem("codex-prism-settings", saved);
  await useSettingsStore.persist.rehydrate();
  expect(useSettingsStore.getState().mathPreview).toBe(false);
});

it("shares only the latest chat size across windows and refreshes on focus", () => {
  const key = "codex-prism-chat-font-size";
  const stop = syncChatFontAcrossWindows();
  try {
    useSettingsStore.getState().setEditorFontSize(18);
    useChatFontStore.getState().setChatFontSize(22);
    expect(localStorage.getItem(key)).toBe("22");
    localStorage.setItem(key, "24");
    window.dispatchEvent(new StorageEvent("storage", { key, newValue: "23" }));
    expect(useChatFontStore.getState().chatFontSize).toBe(24);
    expect(useSettingsStore.getState().editorFontSize).toBe(18);
    useSettingsStore.getState().setEditorFontSize(16);
    expect(localStorage.getItem(key)).toBe("24");
    localStorage.setItem(key, "20");
    window.dispatchEvent(new Event("focus"));
    expect(useChatFontStore.getState().chatFontSize).toBe(20);
    localStorage.removeItem(key);
    window.dispatchEvent(new StorageEvent("storage", { key }));
    expect(useChatFontStore.getState().chatFontSize).toBe(14);
  } finally {
    stop();
  }
});

it.each([[8, 10], [38, 32], [15.7, 16], [Number.NaN, 14]])(
  "normalizes chat font size %s to %s",
  (input, expected) => {
    useChatFontStore.getState().setChatFontSize(input);
    expect(useChatFontStore.getState().chatFontSize).toBe(expected);
  },
);
