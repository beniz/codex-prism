import { remoteResearchName } from "@/lib/chat-activity";
import type { ChatItem } from "@/stores/agent-chat-store";

interface ResearchRow {
  id: string;
  item?: ChatItem;
  children: ChatItem[];
  source?: string;
}

type HistoryRow =
  | ResearchRow
  | { id: string; item: ChatItem; children?: undefined };

export function historyRows(messages: ChatItem[]): HistoryRow[] {
  const calls = new Map<string, ResearchRow>();
  const pending = new Map<string, ResearchRow[]>();
  const runs = new Map<string, ResearchRow>();
  for (const item of messages) {
    if (item.remoteSource || !remoteResearchName(item)) continue;
    const row: ResearchRow = { id: item.id, item, children: [] };
    calls.set(item.id, row);
    if (item.researchKey) {
      const queue = pending.get(item.researchKey) ?? [];
      queue.push(row);
      pending.set(item.researchKey, queue);
    }
  }
  // Restored journals identify the exact parent. Live calls on the two
  // connections share a turn-scoped fingerprint, even when sources repeat.
  const claimed = new Set<string>();
  for (const item of messages) {
    const row = item.remoteParentId && calls.get(item.remoteParentId);
    if (row && item.remoteRunId) {
      runs.set(item.remoteRunId, row);
      claimed.add(row.id);
    }
  }
  const rows: HistoryRow[] = [];
  for (const item of messages) {
    if (item.type === "reasoning") continue;
    if (!item.remoteRunId) {
      rows.push(calls.get(item.id) ?? { id: item.id, item });
      continue;
    }
    let row = runs.get(item.remoteRunId);
    if (!row) {
      const queue = item.researchKey && pending.get(item.researchKey);
      if (queue) {
        while (queue.length && claimed.has(queue[0].id)) queue.shift();
        row = queue.shift();
      }
      if (!row) {
        row = { id: item.remoteRunId, children: [] };
        rows.push(row);
      }
      runs.set(item.remoteRunId, row);
    }
    row.source = item.remoteSource;
    row.children.push(item);
  }
  return rows;
}
