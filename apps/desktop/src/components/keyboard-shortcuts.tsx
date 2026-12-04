import { useState } from "react";
import { CircleHelp } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { shortcutGroups, shortcutLabel, shortcuts } from "@/lib/shortcuts";

export function KeyboardShortcuts() {
  const [open, setOpen] = useState(false);
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogTrigger asChild>
        <Button
          variant="ghost"
          size="icon"
          className="size-6"
          aria-label="Keyboard shortcuts"
          title="Keyboard shortcuts"
        >
          <CircleHelp className="size-3.5" />
        </Button>
      </DialogTrigger>
      <DialogContent
        className="max-h-[85vh] overflow-y-auto"
        onKeyDown={(event) => {
          if (event.key !== "Tab") event.stopPropagation();
          if (event.key === "Escape") setOpen(false);
        }}
      >
        <DialogHeader>
          <DialogTitle>Keyboard shortcuts</DialogTitle>
          <DialogDescription>
            Shortcuts for this platform, grouped by where you use them.
          </DialogDescription>
        </DialogHeader>
        {shortcutGroups.map(({ group, entries }) => (
          <section key={group}>
            <h3 className="mb-1 font-medium">{group}</h3>
            <dl className="divide-y">
              {entries.map((id) => {
                const entry = shortcuts[id];
                return (
                  <div
                    key={id}
                    className="flex items-center justify-between gap-3 py-1.5 text-sm"
                  >
                    <dt>
                      {entry.action}
                      {"context" in entry && (
                        <small className="block text-muted-foreground">
                          {entry.context}
                        </small>
                      )}
                    </dt>
                    <dd>
                      <kbd className="whitespace-nowrap rounded border bg-muted px-1.5 py-0.5 text-xs">
                        {shortcutLabel(id)}
                      </kbd>
                    </dd>
                  </div>
                );
              })}
            </dl>
          </section>
        ))}
      </DialogContent>
    </Dialog>
  );
}
