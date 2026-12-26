import { useCallback, useEffect, useState } from "react";
import { Button, Checkbox, ConfirmDialog, List, PageHeader, Row, Section } from "../../components/ui";
import type { CleanItem } from "../../lib/bindings/CleanItem";
import type { CleanReport } from "../../lib/bindings/CleanReport";
import type { Leftover } from "../../lib/bindings/Leftover";
import { formatBytes, formatTime } from "../../lib/format";
import { api, errorText } from "../../lib/ipc";
import { useApp } from "../../stores/app";
import { t } from "../../strings/en";
import { Storage } from "./Storage";

export function Cleaner() {
  return (
    <>
      <PageHeader title={t.modules.cleaner.name}>{t.modules.cleaner.summary}</PageHeader>
      <CleanUp />
      <Storage />
      <Leftovers />
    </>
  );
}

function useSelection() {
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const toggle = (id: string, on: boolean) => {
    const next = new Set(selected);
    if (on) next.add(id);
    else next.delete(id);
    setSelected(next);
  };
  return { selected, toggle, reset: setSelected };
}

function CleanUp() {
  const { busy, run, setNotice } = useApp();
  const [items, setItems] = useState<CleanItem[] | null>(null);
  const { selected, toggle, reset } = useSelection();
  const [asking, setAsking] = useState(false);
  const text = t.cleaner;

  const scan = useCallback(async () => {
    setItems(null);
    try {
      const found = await api.cleanScan();
      setItems(found);
      reset(new Set(found.filter((i) => i.suggested && !i.blocked && i.scope === "user").map((i) => i.id)));
    } catch (e) {
      setItems([]);
      setNotice({ kind: "error", text: errorText(e) });
    }
  }, [reset, setNotice]);
  useEffect(() => void scan(), [scan]);

  const chosen = items?.filter((i) => selected.has(i.id)) ?? [];
  const size = chosen.reduce((sum, i) => sum + (i.bytes ?? 0), 0);
  const nameOf = (item: CleanItem) => text.items[item.id]?.name ?? item.id;

  const clean = async () => {
    setAsking(false);
    const report = await run(async () => {
      const total: CleanReport = { freed: 0, files: 0, skipped: 0 };
      // Asked first, so that a declined UAC prompt leaves everything untouched.
      for (const scope of ["machine", "user"] as const) {
        const ids = chosen.filter((i) => i.scope === scope).map((i) => i.id);
        if (ids.length === 0) continue;
        const part = await api.clean(scope, ids);
        total.freed += part.freed;
        total.files += part.files;
        total.skipped += part.skipped;
      }
      return total;
    });
    await scan();
    if (!report) return;
    const freed = formatBytes(report.freed);
    setNotice({ kind: "ok", text: report.skipped > 0 ? text.doneSkipped(freed, report.skipped) : text.done(freed) });
  };

  return (
    <Section title={text.title} hint={text.hint} actions={
      <>
        <Button disabled={busy || !items} onClick={scan}>{text.scan}</Button>
        <Button variant="primary" disabled={busy || chosen.length === 0} onClick={() => setAsking(true)}>{size > 0 ? text.cleanSize(formatBytes(size)) : text.clean}</Button>
      </>
    }>
      {!items && <p role="status" className="text-muted">{text.scanning}</p>}
      {items?.length === 0 && <p className="text-muted">{text.nothing}</p>}
      {items && items.length > 0 && (
        <List>
          {items.map((item) => (
            <label key={item.id} className="flex items-center gap-4 px-4 py-2.5">
              <Checkbox label={nameOf(item)} checked={selected.has(item.id)} disabled={busy || item.blocked} onChange={(on) => toggle(item.id, on)} />
              <span className="min-w-0 flex-1">
                <span className="block font-medium">{nameOf(item)}</span>
                <span className="block text-[13px] text-muted">
                  {text.items[item.id]?.description} {item.scope === "machine" && text.admin}
                  {item.blocked && <span className="text-warn"> {text.closeFirst}</span>}
                </span>
              </span>
              <span className={`shrink-0 tabular-nums ${item.bytes === null ? "text-[13px] text-muted" : ""}`}>
                {item.bytes === null ? text.needsApproval : formatBytes(item.bytes)}
              </span>
            </label>
          ))}
        </List>
      )}
      <p className="mt-2 flex flex-wrap items-center gap-x-2 text-[13px] text-muted">
        {text.oldWindows}
        <Button variant="quiet" onClick={() => run(api.openStorageSettings)}>{text.openStorage}</Button>
      </p>
      {asking && (
        <ConfirmDialog danger title={text.confirmTitle} body={text.confirmBody} confirm={text.clean}
          items={chosen.map((i) => (i.bytes === null ? nameOf(i) : `${nameOf(i)}, ${formatBytes(i.bytes)}`))}
          onConfirm={clean} onCancel={() => setAsking(false)} />
      )}
    </Section>
  );
}

function Leftovers() {
  const { busy, run, setNotice } = useApp();
  const [found, setFound] = useState<Leftover[] | null>(null);
  const { selected, toggle, reset } = useSelection();
  const [asking, setAsking] = useState(false);
  const text = t.leftovers;

  const find = async () => {
    const list = await run(api.findLeftovers);
    if (list) setFound(list);
    reset(new Set());
  };
  const recycle = async () => {
    setAsking(false);
    const done = await run(async () => {
      await api.recycleLeftovers([...selected]);
      return true;
    });
    await find();
    if (done) setNotice({ kind: "ok", text: text.done });
  };

  return (
    <Section title={text.title} hint={text.hint} actions={found && found.length > 0
      ? <Button disabled={busy || selected.size === 0} onClick={() => setAsking(true)}>{selected.size > 0 ? text.recycle(selected.size) : text.recycleNone}</Button>
      : <Button disabled={busy} onClick={find}>{text.find}</Button>
    }>
      {found?.length === 0 && <p className="text-muted">{text.none}</p>}
      {found && found.length > 0 && (
        <List>
          {found.map((item) => (
            <Row key={item.path} hint={<span className="pl-7">{text.changed(formatTime(item.lastChanged))}</span>} label={
              <label className="flex items-center gap-3">
                <Checkbox label={item.name} checked={selected.has(item.path)} disabled={busy} onChange={(on) => toggle(item.path, on)} />
                <span className="font-medium break-all" title={item.path}>{item.name}</span>
              </label>
            }>
              {formatBytes(item.bytes)}
              <Button variant="quiet" aria-label={t.storage.showOf(item.name)} onClick={() => run(() => api.showInExplorer(item.path))}>{t.storage.show}</Button>
            </Row>
          ))}
        </List>
      )}
      {asking && (
        <ConfirmDialog title={text.confirmTitle} body={text.confirmBody} items={[...selected]} confirm={text.confirm}
          onConfirm={recycle} onCancel={() => setAsking(false)} />
      )}
    </Section>
  );
}
