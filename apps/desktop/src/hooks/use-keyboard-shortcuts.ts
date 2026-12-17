import { useEffect } from "react";
import { invoke } from "@/lib/backend";
import { getAppZoomAction, shouldHandleAppZoomShortcut } from "@/lib/app-zoom";
import { useChatFontStore } from "@/stores/settings-store";
import { useDocumentStore } from "@/stores/document-store";

export function useKeyboardShortcuts() {
  useEffect(() => {
    let fontTimer: number | undefined;
    const hideFontSize = () => {
      fontTimer = undefined;
      useChatFontStore.setState({ showFontSize: false });
    };
    const handleZoomKeyDown = (e: KeyboardEvent) => {
      const zoomAction = getAppZoomAction(e);
      if (!zoomAction || !shouldHandleAppZoomShortcut(e.target)) {
        return;
      }

      e.preventDefault();
      e.stopPropagation();
      if (
        !e.isComposing &&
        zoomAction !== "reset" &&
        e.target instanceof Element &&
        e.target.closest("[data-chat-font-shortcuts]")
      ) {
        const { chatFontSize, setChatFontSize } = useChatFontStore.getState();
        setChatFontSize(chatFontSize + (zoomAction === "in" ? 1 : -1));
        useChatFontStore.setState({ showFontSize: true });
        window.clearTimeout(fontTimer);
        fontTimer = window.setTimeout(hideFontSize, 1500);
      }
    };

    const handleKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key === "s") {
        e.preventDefault();
        const state = useDocumentStore.getState();
        state.setIsSaving(true);
        state.saveCurrentFile().finally(() => {
          setTimeout(() => state.setIsSaving(false), 500);
        });
      }

      if (
        (e.metaKey || e.ctrlKey) &&
        e.shiftKey &&
        e.key.toLowerCase() === "n"
      ) {
        e.preventDefault();
        invoke("create_new_window").catch(console.error);
      }

      // Leave Cmd/Ctrl+X available for the native Cut action.
      // Cmd+Shift+X (macOS) / Ctrl+Shift+X (others): Capture & Ask
      if (
        (e.metaKey || e.ctrlKey) &&
        e.key.toLowerCase() === "x" &&
        e.shiftKey &&
        !e.altKey &&
        !e.isComposing
      ) {
        e.preventDefault();
        window.dispatchEvent(new CustomEvent("toggle-capture-mode"));
      }

      // Cmd+Shift+D (macOS) / Ctrl+Shift+D (others): Toggle debug panel
      if (
        (e.metaKey || e.ctrlKey) &&
        e.shiftKey &&
        e.key.toLowerCase() === "d"
      ) {
        e.preventDefault();
        window.dispatchEvent(new CustomEvent("toggle-debug-panel"));
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    document.addEventListener("keydown", handleZoomKeyDown, true);
    return () => {
      if (fontTimer !== undefined) {
        window.clearTimeout(fontTimer);
        hideFontSize();
      }
      window.removeEventListener("keydown", handleKeyDown);
      document.removeEventListener("keydown", handleZoomKeyDown, true);
    };
  }, []);
}
