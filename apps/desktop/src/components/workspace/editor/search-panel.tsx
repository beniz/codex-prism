import { shortcutLabel } from "@/lib/shortcuts";
import {
  closeSearchPanel,
  findNext,
  findPrevious,
  getSearchQuery,
  openSearchPanel,
  replaceAll,
  replaceNext,
  SearchQuery,
  searchPanelOpen,
  setSearchQuery,
} from "@codemirror/search";
import type { EditorView, Panel } from "@codemirror/view";
import { useAgentChatStore } from "@/stores/agent-chat-store";
import { useCollaborationLock } from "@/lib/collaboration";
import { useDocumentStore } from "@/stores/document-store";

export function openSourceSearch(
  view: EditorView,
  expand = false,
  focus = true,
) {
  if (!searchPanelOpen(view.state)) {
    const { from, to } = view.state.selection.main;
    const previous = getSearchQuery(view.state);
    openSearchPanel(view);
    const selected =
      view.state.doc.lineAt(from).to >= to && to > from
        ? view.state.sliceDoc(from, to)
        : previous.search;
    view.dispatch({
      effects: setSearchQuery.of(
        new SearchQuery({ ...previous, search: selected, literal: true }),
      ),
    });
  }
  const row = view.dom.querySelector<HTMLElement>("[data-replace-row]");
  if (expand && row?.hidden)
    view.dom.querySelector<HTMLButtonElement>("[data-expand]")?.click();
  const field = view.dom.querySelector<HTMLInputElement>(
    expand ? "[data-replacement]" : "[main-field]",
  );
  if (focus) {
    field?.focus();
    field?.select();
  }
  return true;
}

export function createSourceSearchPanel(
  view: EditorView,
  onOpen: (open: boolean) => void,
): Panel {
  const dom = document.createElement("div");
  dom.className = "space-y-1 bg-background p-2 text-xs text-foreground";
  function row() {
    const el = document.createElement("div");
    el.className = "flex flex-wrap items-center gap-1";
    dom.append(el);
    return el;
  }
  const findRow = row(),
    replaceRow = row();
  replaceRow.dataset.replaceRow = "";
  replaceRow.hidden = true;
  function input(parent: HTMLElement, label: string) {
    const el = document.createElement("input");
    el.placeholder = label;
    el.setAttribute("aria-label", label);
    el.className = "w-40 rounded border bg-background px-2 py-1";
    parent.append(el);
    return el;
  }
  function button(parent: HTMLElement, label: string, action: () => void) {
    const el = document.createElement("button");
    el.type = "button";
    el.textContent = label;
    el.className =
      "rounded px-1.5 py-1 hover:bg-muted aria-pressed:bg-primary aria-pressed:text-primary-foreground disabled:opacity-50";
    el.onclick = action;
    parent.append(el);
    return el;
  }
  const field = input(findRow, "Find");
  field.setAttribute("main-field", "true");
  const replacement = input(replaceRow, "Replace with");
  replacement.dataset.replacement = "";
  const query = () => getSearchQuery(view.state);
  const commit = (patch: Partial<SearchQuery>) =>
    view.dispatch({
      effects: setSearchQuery.of(
        new SearchQuery({ ...query(), ...patch, literal: true }),
      ),
    });
  field.oninput = () => commit({ search: field.value });
  replacement.oninput = () => commit({ replace: replacement.value });
  const options = (["caseSensitive", "wholeWord", "regexp"] as const).map(
    (key, i) => ({
      key,
      el: button(findRow, ["Match case", "Whole word", "Regex"][i], () =>
        commit({ [key]: !query()[key] }),
      ),
    }),
  );
  const previous = button(findRow, "Previous", () => findPrevious(view));
  const next = button(findRow, "Next", () => findNext(view));
  const expand = button(findRow, "Replace…", () => {
    replaceRow.hidden = !replaceRow.hidden;
    expand.setAttribute("aria-expanded", String(!replaceRow.hidden));
  });
  expand.dataset.expand = "";
  expand.title = `Replace (${shortcutLabel("replace")})`;
  expand.setAttribute("aria-expanded", "false");
  function close() {
    closeSearchPanel(view);
    view.focus();
  }
  button(findRow, "Close", close);
  const status = document.createElement("span");
  status.setAttribute("role", "status");
  findRow.append(status);
  const one = button(replaceRow, "Replace", () => replaceNext(view));
  const all = button(replaceRow, "Replace all", () => replaceAll(view));

  function sync() {
    const q = query();
    field.value = q.search;
    replacement.value = q.replace;
    for (const { key, el } of options)
      el.setAttribute("aria-pressed", String(q[key]));
    const project = useDocumentStore.getState().projectId;
    const locked =
      useAgentChatStore.getState().locked ||
      (!!project && useCollaborationLock.getState().projectId === project);
    one.disabled = all.disabled = locked || view.state.readOnly || !q.valid;
    previous.disabled = next.disabled = !q.valid;
  }
  let timer: ReturnType<typeof setTimeout>;
  function count(selectMatch = false) {
    clearTimeout(timer);
    const state = view.state,
      q = query();
    status.textContent =
      q.search && !q.valid ? "Invalid regular expression" : "";
    if (!q.valid) return;
    const cursor = q.getCursor(state),
      selection = state.selection.main;
    let total = 0,
      current = 0;
    let first: { from: number; to: number } | undefined;
    let afterCursor: typeof first;
    function slice() {
      const deadline = performance.now() + 5;
      do {
        const match = cursor.next();
        if (match.done) {
          const target = afterCursor ?? first;
          if (selectMatch && target && !current) {
            view.dispatch({
              selection: { anchor: target.from, head: target.to },
              scrollIntoView: true,
            });
            return;
          }
          status.textContent = current
            ? `${current} of ${total}`
            : total
              ? `${total} ${total === 1 ? "match" : "matches"}`
              : "No results";
          return;
        }
        total++;
        first ??= match.value;
        if (match.value.from >= selection.from) afterCursor ??= match.value;
        if (
          match.value.from === selection.from &&
          match.value.to === selection.to
        )
          current = total;
      } while (performance.now() < deadline);
      timer = setTimeout(slice, 0);
    }
    timer = setTimeout(slice, 100);
  }
  dom.onkeydown = (e) => {
    if (e.isComposing) return;
    if (e.key === "Escape") close();
    else if (
      (e.ctrlKey || e.metaKey) &&
      !e.altKey &&
      e.key.toLowerCase() === "f"
    )
      openSourceSearch(view, e.shiftKey);
    else if (e.key === "Enter" && e.target === field && query().valid)
      (e.shiftKey ? findPrevious : findNext)(view);
    else if (e.key === "Enter" && e.target === replacement && !one.disabled)
      replaceNext(view);
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
  const unsubscribeAgent = useAgentChatStore.subscribe((s, p) => {
    if (s.locked !== p.locked) sync();
  });
  const unsubscribeCollaboration = useCollaborationLock.subscribe(sync);
  return {
    dom,
    top: true,
    mount() {
      onOpen(true);
      sync();
      count();
    },
    update(update) {
      const before = getSearchQuery(update.startState),
        after = query();
      if (before !== after || update.docChanged || update.selectionSet) {
        sync();
        count(
          before.search !== after.search ||
            before.regexp !== after.regexp ||
            before.caseSensitive !== after.caseSensitive ||
            before.wholeWord !== after.wholeWord,
        );
      }
    },
    destroy() {
      clearTimeout(timer);
      unsubscribeAgent();
      unsubscribeCollaboration();
      onOpen(false);
    },
  };
}
