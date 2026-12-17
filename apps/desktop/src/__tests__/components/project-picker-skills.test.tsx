import { act } from "react";
import { createRoot } from "react-dom/client";
import { beforeEach, expect, it, vi } from "vitest";
import { useChatFontStore, useSettingsStore } from "@/stores/settings-store";
import { ProjectPicker } from "@/components/project-picker";

const { invoke, skillsOpened, agent, python } = vi.hoisted(() => ({
  invoke: vi.fn(),
  skillsOpened: vi.fn(),
  agent: { status: "ready", checkStatus: vi.fn() },
  python: {
    status: "ready",
    version: "test",
    isInstalling: false,
    checkStatus: vi.fn(),
    install: vi.fn(),
    _finishInstall: vi.fn(),
  },
}));
vi.mock("@/lib/backend", () => ({
  invoke,
  listen: vi.fn(async () => () => {}),
}));
vi.mock("@tauri-apps/api/app", () => ({
  getVersion: vi.fn(async () => "1.6.0"),
}));
vi.mock("@/stores/agent-setup-store", () => ({
  useAgentSetupStore: (select: (s: typeof agent) => unknown) => select(agent),
}));
vi.mock("@/stores/uv-setup-store", () => ({
  useUvSetupStore: (select: (s: typeof python) => unknown) => select(python),
}));
vi.mock("@/stores/document-store", () => ({
  useDocumentStore: (select: (s: unknown) => unknown) =>
    select({ openProject: vi.fn() }),
}));
vi.mock("@/components/project-wizard", () => ({ ProjectWizard: () => null }));
vi.mock("@/components/agent-setup", () => ({ AgentSetup: () => null }));
vi.mock("@/components/latex-setup", () => ({ LatexSetup: () => null }));
vi.mock("@/components/scientific-skills/scientific-skills-onboarding", () => ({
  ScientificSkillsOnboarding: ({ onClose }: { onClose: () => void }) => {
    skillsOpened();
    return <button onClick={onClose}>Close skill selection</button>;
  },
}));

beforeEach(() => {
  vi.clearAllMocks();
  localStorage.clear();
  (globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
});

it.each([false, true])(
  "opens skills only on request and refreshes status on close (installed: %s)",
  async (installed) => {
    let skillCount = installed ? 2 : 0;
    invoke.mockImplementation(async (command: string) => {
      if (command === "list_default_projects") return [];
      if (command === "check_skills_installed") {
        return { installed: skillCount > 0, skill_count: skillCount, location: "" };
      }
      throw new Error(`Unexpected command: ${command}`);
    });
    const host = document.createElement("div");
    document.body.append(host);
    const root = createRoot(host);
    const click = async (label: string) => {
      const button = Array.from(host.querySelectorAll("button")).find(
        (b) => b.textContent?.trim() === label,
      );
      expect(button, label).toBeDefined();
      await act(async () => button!.click());
    };
    try {
      await act(async () => root.render(<ProjectPicker />));
      expect(skillsOpened).not.toHaveBeenCalled();
      await click("Settings");
      expect(skillsOpened).not.toHaveBeenCalled();
      const environment = Array.from(host.querySelectorAll("button")).find(
        (b) => b.textContent?.includes("Python / Skills"),
      )!;
      await act(async () => environment.click());
      expect(host.textContent).toContain("Scientific Skills");
      expect(skillsOpened).not.toHaveBeenCalled();
      await click(installed ? "Manage" : "Install");
      await vi.waitFor(() => expect(skillsOpened).toHaveBeenCalled());
      skillCount = 3;
      await click("Close skill selection");
      expect(host.textContent).toContain("3 skills");
      expect(host.textContent).not.toContain("Close skill selection");
      expect(invoke.mock.calls.map(([command]) => command)).toEqual([
        "list_default_projects",
        "check_skills_installed",
        "check_skills_installed",
      ]);
      expect(python.install).not.toHaveBeenCalled();
    } finally {
      await act(async () => root.unmount());
      host.remove();
    }
  },
);

it("opens the shortcut guide beside GitHub and returns focus to Help", async () => {
  invoke.mockResolvedValue([]);
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  try {
    await act(async () => root.render(<ProjectPicker />));
    const help = host.querySelector<HTMLButtonElement>('button[aria-label="Keyboard shortcuts"]')!;
    expect(help.nextElementSibling?.getAttribute("title")).toBe("GitHub");
    help.focus();
    await act(async () => help.click());
    expect(document.querySelector('[role="dialog"]')?.textContent).toContain("Find and replace");
    await act(async () => document.activeElement!.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape", bubbles:true})));
    await vi.waitFor(() => expect(document.activeElement).toBe(help));
  } finally { await act(async () => root.unmount()); host.remove(); }
});

it("configures the chat font size in Settings → Chat", async () => {
  invoke.mockResolvedValue([]);
  const original = useSettingsStore.getState();
  const font = useChatFontStore.getState();
  const host = document.createElement("div");
  const root = createRoot(host);
  const click = async (text: string) => {
    const button = Array.from(host.querySelectorAll("button")).find(
      (b) => b.textContent?.startsWith(text),
    )!;
    await act(async () => button.click());
  };
  try {
    await act(async () => root.render(<ProjectPicker />));
    await click("Settings");
    await click("Chat");
    const select = host.querySelector<HTMLSelectElement>('select[aria-label="Chat font size"]')!;
    expect(select.value).toBe("14");
    await act(async () => {
      select.value = "22";
      select.dispatchEvent(new Event("change", { bubbles: true }));
    });
    expect(useChatFontStore.getState().chatFontSize).toBe(22);
    const preview = select.closest("section")!.querySelector("p")!;
    expect(preview.style.fontSize).toBe("22px");
    await act(async () => font.setChatFontSize(18));
    expect(select.value).toBe("18");
    expect(preview.style.fontSize).toBe("18px");
    expect(useSettingsStore.getState().editorFontSize).toBe(original.editorFontSize);
  } finally {
    await act(async () => root.unmount());
    font.setChatFontSize(font.chatFontSize);
  }
});
