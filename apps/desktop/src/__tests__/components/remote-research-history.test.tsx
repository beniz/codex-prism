import { act, createRef } from "react";
import { createRoot } from "react-dom/client";
import { expect, it } from "vitest";
import { ChatHistory } from "@/components/agent-chat/chat-history";
import { historyRows } from "@/components/agent-chat/research-history";
import type { ChatItem } from "@/stores/agent-chat-store";

const prompt =
  "Benchmark the CPU and GPU.\nFILE bootstrap.py\n" +
  "print('batch')\n".repeat(300);
const call = (id: string, key: string, tool = "remote_research"): ChatItem => ({
  id,
  researchKey: key,
  type: "mcpToolCall",
  status: "inProgress",
  text: "",
  activity: { tool, arguments: { prompt } },
});
const child = (id: string, key: string, run: string): ChatItem => ({
  type: "agentMessage",
  id,
  text: id,
  researchKey: key,
  remoteRunId: run,
  remoteSource: "Cluster",
});

it("keeps overlapping remote calls separate and uses restored parent IDs", () => {
  const local = { id: "local", text: "Summary", type: "agentMessage" };
  const a = call("a", "key"),
    b = call("b", "key"),
    c = call("c", "other");
  const rows = historyRows([
    a,
    b,
    c,
    child("one", "key", "first"),
    local,
    child("three", "other", "third"),
    { ...child("two", "key", "second"), remoteParentId: "b" },
    child("more", "key", "first"),
  ]);
  expect(rows.map((row) => row.id)).toEqual(["a", "b", "c", "local"]);
  expect(rows.map((row) => row.children?.map((item) => item.id))).toEqual([
    ["one", "more"],
    ["two"],
    ["three"],
    undefined,
  ]);
});

it.each([
  "remote_research",
  "remote_search",
])("collapses %s, its long prompt, and command output independently", async (tool) => {
  const host = document.createElement("div");
  const root = createRoot(host);
  const viewport = createRef<HTMLDivElement>();
  const entries = Array.from({ length: 70 }, (_, i) =>
    child(`Update ${i}`, "key", "run"),
  );
  const command = {
    ...child("cmd", "key", "run"),
    type: "commandExecution",
    text: "epoch 5",
    activity: { command: "train" },
  };
  const item = call("outer", "key", tool);
  const render = (messages: ChatItem[]) =>
    act(async () =>
      root.render(<ChatHistory messages={messages} viewport={viewport} />),
    );
  const toggle = async (label: string, open: boolean) => {
    const details = [...host.querySelectorAll("details")].find((d) =>
      d.querySelector("summary")?.textContent?.includes(label),
    )!;
    await act(async () => {
      details.open = open;
      details.dispatchEvent(new Event("toggle"));
    });
  };
  try {
    await render([item, ...entries, command]);
    expect(host.querySelectorAll("details")).toHaveLength(1);
    expect(host.textContent).toContain("Running");
    expect(host.textContent).not.toContain("bootstrap.py");
    expect(host.textContent).not.toContain("Update 0");
    await toggle(tool, true);
    expect(host.textContent).toContain("Update 0");
    expect(host.textContent).not.toContain("bootstrap.py");
    await toggle("Research prompt", true);
    expect(host.textContent).toContain(prompt);
    await toggle("Research prompt", false);
    await toggle("Remote command", true);
    expect(host.textContent).toContain("epoch 5");
    await render([
      { ...item, status: "completed" },
      ...entries,
      command,
      child("Done", "key", "run"),
    ]);
    expect(host.textContent).toContain("Done");
    expect(host.textContent).toContain("Completed");
    await toggle(tool, false);
    expect(host.textContent).not.toContain("epoch 5");
    expect(host.textContent).not.toContain("Update 0");
  } finally {
    await act(async () => root.unmount());
  }
});
