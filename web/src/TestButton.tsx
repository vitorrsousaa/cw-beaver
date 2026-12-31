import { useState } from "react";
import { api, useAgents, usePoll, type ServerInfo, type Task } from "./api";
import { Button, Hint } from "./ui";

/** Opens a session in the terminal that tests a Ready for QA card in its test environment. */
export function TestButton({
  t,
  onOpened,
  onError,
}: {
  t: Task;
  onOpened: () => void;
  onError: (message: string) => void;
}) {
  const [busy, setBusy] = useState(false);
  const agents = useAgents(t.project);
  const server = usePoll<ServerInfo>("/api/server", 30000);
  if (t.column !== "ready_for_qa" || !agents?.qaTest || !server.data?.local) return null;

  const open = async () => {
    setBusy(true);
    try {
      await api("POST", `/api/tasks/${t.id}/test`);
      onOpened();
    } catch (e) {
      onError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Hint text="Opens the terminal with a session that tests this card in its test environment. You sign in and decide what is posted.">
      <Button
        variant="primary"
        disabled={busy}
        onClick={(e) => {
          e.stopPropagation();
          open();
        }}
      >
        {busy ? "Opening…" : "Test"}
      </Button>
    </Hint>
  );
}
