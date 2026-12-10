import { useId, useState } from "react";
import type { useProjectCreation } from "@/hooks/use-project-creation";
import { Textarea } from "@/components/ui/textarea";
import { Button } from "@/components/ui/button";

export function ProjectSetup({
  creation,
}: {
  creation: ReturnType<typeof useProjectCreation>;
}) {
  const instructionsId = useId();
  const [message, setMessage] = useState("");
  const {
    sourceSettings,
    setSourceSettings,
    conversation,
    settingUp,
    isCreating,
  } = creation;
  return (
    <>
      <label
        htmlFor={instructionsId}
        className="grid gap-2 font-semibold text-sm"
      >
        Shared project instructions
        <Textarea
          id={instructionsId}
          value={sourceSettings.instructions}
          rows={2}
          disabled={isCreating}
          className="font-normal"
          placeholder="Standing guidance for every project chat"
          onChange={(event) => {
            const instructions = event.target.value;
            setSourceSettings((old) => ({ ...old, instructions }));
          }}
        />
      </label>
      <details className="space-y-3 rounded-xl border p-3">
        <summary className="cursor-pointer font-semibold text-sm">
          Set up with Codex
        </summary>
        <div role="log" className="max-h-48 space-y-2 overflow-auto text-sm">
          {conversation.map((entry, i) => (
            <p key={i} className="whitespace-pre-wrap">
              <b>{entry.role}</b> {entry.text}
            </p>
          ))}
        </div>
        <Textarea
          aria-label="Setup message"
          value={message}
          onChange={(e) => setMessage(e.target.value)}
          placeholder="Describe the project, its sources, or a change to the form."
        />
        {settingUp ? (
          <Button variant="outline" onClick={creation.cancelSetup}>
            Cancel setup reply
          </Button>
        ) : (
          <Button
            variant="outline"
            disabled={!message.trim() || isCreating}
            onClick={() => {
              void creation.askSetup(message);
              setMessage("");
            }}
          >
            Send setup message
          </Button>
        )}
      </details>
    </>
  );
}
