import { useState } from "react";
import { Button, List, PageHeader, Row, Section } from "../../components/ui";
import type { RestorePoint } from "../../lib/bindings/RestorePoint";
import { formatTime } from "../../lib/format";
import { api } from "../../lib/ipc";
import { useApp } from "../../stores/app";
import { t } from "../../strings/en";
import { Profiles } from "./Profiles";
import { RescueTools } from "./RescueTools";
import { ChangeRow } from "./ChangeRow";

export function Rescue() {
  const { history, busy } = useApp();
  return (
    <>
      <PageHeader title={t.modules.rescue.name}>{t.modules.rescue.summary}</PageHeader>
      <Section title={t.history.title}>
        {history && history.unreadable.length > 0 && (
          <div className="mb-3 rounded-lg border border-warn bg-panel px-4 py-3">
            <p>{t.history.unreadable}</p>
            <ul className="mt-1 text-[13px] break-all text-muted select-text">
              {history.unreadable.map((line) => <li key={line}>{line}</li>)}
            </ul>
          </div>
        )}
        {!history && !busy && <p className="text-muted">{t.common.loading}</p>}
        {history?.changes.length === 0 && <p className="text-muted">{t.history.empty}</p>}
        {history && history.changes.length > 0 && (
          <List>{history.changes.map((change) => <ChangeRow key={change.id} change={change} />)}</List>
        )}
      </Section>
      <RestorePoints />
      <Profiles />
      <RescueTools />
    </>
  );
}

function RestorePoints() {
  const { busy, run, setNotice } = useApp();
  const [points, setPoints] = useState<RestorePoint[] | null>(null);
  const [creating, setCreating] = useState(false);
  const text = t.restorePoints;

  const show = async () => setPoints((await run(api.listRestorePoints)) ?? points);
  const create = async () => {
    setCreating(true);
    const result = await run(async () => {
      const made = await api.createRestorePoint();
      setPoints(await api.listRestorePoints());
      return made;
    });
    setCreating(false);
    if (result) setNotice({ kind: "ok", text: result.created ? text.created : text.skipped });
  };

  return (
    <Section title={text.title} hint={text.body} actions={
      <>
        {!points && <Button disabled={busy} onClick={show}>{text.show}</Button>}
        <Button disabled={busy} onClick={create}>{creating ? text.creating : text.create}</Button>
      </>
    }>
      {points?.length === 0 && <p>{text.empty}</p>}
      {points && points.length > 0 && (
        <List>
          {points.map((p) => <Row key={p.sequenceNumber} label={p.description} hint={`#${p.sequenceNumber}`}>{formatTime(p.createdAt)}</Row>)}
        </List>
      )}
    </Section>
  );
}
