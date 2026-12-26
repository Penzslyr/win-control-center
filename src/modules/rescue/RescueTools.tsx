import { useState } from "react";
import { Button, ConfirmDialog, List, Row, Section } from "../../components/ui";
import type { RescueTool } from "../../lib/bindings/RescueTool";
import { api } from "../../lib/ipc";
import { useApp } from "../../stores/app";
import { t } from "../../strings/en";

const tools: RescueTool[] = ["flushDns", "restartExplorer", "checkSystemFiles", "repairImage", "resetWinsock"];

export function RescueTools() {
  const { busy, run, setNotice } = useApp();
  const [asking, setAsking] = useState<RescueTool | null>(null);
  const text = t.rescueTools;
  const start = async (tool: RescueTool) => {
    setAsking(null);
    const done = await run(async () => {
      await api.runRescueTool(tool);
      return true;
    });
    if (done) setNotice({ kind: "ok", text: text.items[tool].done });
  };
  return (
    <Section title={text.title} hint={text.body}>
      <List>
        {tools.map((tool) => {
          const { name, description, confirm } = text.items[tool];
          return (
            <Row key={tool} label={name} hint={<span className="block max-w-[60ch]">{description}</span>}>
              <Button aria-label={`${text.run}: ${name}`} disabled={busy} onClick={() => (confirm ? setAsking(tool) : start(tool))}>{text.run}</Button>
            </Row>
          );
        })}
      </List>
      {asking && (
        <ConfirmDialog danger={asking === "resetWinsock"} title={`${text.items[asking].name}?`} body={text.items[asking].confirm} confirm={text.run}
          onConfirm={() => start(asking)} onCancel={() => setAsking(null)} />
      )}
    </Section>
  );
}
