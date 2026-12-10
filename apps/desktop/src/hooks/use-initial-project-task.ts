import { useEffect } from "react";
import { useDocumentStore } from "@/stores/document-store";
import { useAgentChatStore } from "@/stores/agent-chat-store";

export function useInitialProjectTask() {
  const initialized = useDocumentStore((s) => s.initialized);
  const restoringChats = useAgentChatStore((s) => s.restoringChats);
  const pendingInitialPrompt = useAgentChatStore((s) => s.pendingInitialPrompt);
  // Consume pending initial prompt from project wizard
  useEffect(() => {
    if (!initialized || restoringChats || !pendingInitialPrompt) return;
    // Delay to let AgentChatDrawer mount and register event listeners
    const timer = setTimeout(() => {
      if (
        useDocumentStore.getState().projectRoot !==
        useAgentChatStore.getState().pendingInitialProject
      )
        return;
      const prompt = useAgentChatStore.getState().consumePendingInitialPrompt();
      if (prompt) {
        useAgentChatStore.getState().sendPrompt(prompt);
      }
    }, 500);
    return () => clearTimeout(timer);
  }, [initialized, restoringChats, pendingInitialPrompt]);
}
