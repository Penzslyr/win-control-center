import { useCallback, useEffect, useRef, useState } from "react";
import { List, PageHeader, RiskBadge, Section, Select } from "../../components/ui";
import type { StartupItem } from "../../lib/bindings/StartupItem";
import type { StartupMode } from "../../lib/bindings/StartupMode";
import { api, errorText, expectApplied } from "../../lib/ipc";
import { useApp } from "../../stores/app";
import { t } from "../../strings/en";

const DELAYS = [1, 2, 5, 10];

export function Startup() {
  const { busy, history, run, setNotice } = useApp();
  const [items, setItems] = useState<StartupItem[] | null>(null);
  const [filter, setFilter] = useState("");
  const order = useRef<Map<string, number> | null>(null);
  const text = t.startup;

  const load = useCallback(async () => {
    try {
      const found = await api.startupItems();
      // Active items first. The order then stays put, so rows do not jump when changed.
      order.current ??= new Map([...found].sort((a, b) => Number(a.mode.kind === "off") - Number(b.mode.kind === "off")).map((item, i) => [item.id, i]));
      const rank = (item: StartupItem) => order.current?.get(item.id) ?? Infinity;
      setItems([...found].sort((a, b) => (rank(a) < rank(b) ? -1 : rank(a) > rank(b) ? 1 : 0)));
    } catch (e) {
      setNotice({ kind: "error", text: errorText(e) });
    }
  }, [setNotice]);
  // The history changes after every action, also after an undo made elsewhere.
  useEffect(() => void load(), [load, history]);

  const change = (item: StartupItem, mode: StartupMode) =>
    run(() => expectApplied(api.setStartup(item.scope, item.id, mode)));

  const query = filter.trim().toLowerCase();
  const shown = items?.filter((i) => `${i.name} ${i.publisher ?? ""}`.toLowerCase().includes(query)) ?? [];
  const sections = [
    { title: text.apps, hint: undefined, items: shown.filter((i) => i.source !== "task" && i.source !== "shellExtension") },
    { title: text.tasks, hint: text.tasksHint, items: shown.filter((i) => i.source === "task") },
    { title: text.extensions, hint: text.extensionsHint, items: shown.filter((i) => i.source === "shellExtension") },
  ];

  return (
    <>
      <PageHeader title={t.modules.startup.name}>{t.modules.startup.summary} {text.adminHint}</PageHeader>
      <input type="search" value={filter} onChange={(e) => setFilter(e.target.value)} placeholder={text.filter} aria-label={text.filter}
        className="mb-6 min-h-9 w-full max-w-sm rounded-md border border-line bg-panel px-3 placeholder:text-muted" />
      {!items && <p className="text-muted">{t.common.loading}</p>}
      {items && shown.length === 0 && <p className="text-muted">{text.noMatch}</p>}
      {sections.map(({ title, hint, items }) => items.length > 0 && (
        <Section key={title} title={`${title} (${items.length})`} hint={hint}>
          <List>
            {items.map((item) => <ItemRow key={item.id} item={item} disabled={busy} onChange={(mode) => change(item, mode)} />)}
          </List>
        </Section>
      ))}
    </>
  );
}

function modeKey(mode: StartupMode): string {
  return mode.kind === "delayed" ? String(mode.minutes) : mode.kind;
}

function parseMode(key: string): StartupMode {
  return key === "on" || key === "off" ? { kind: key } : { kind: "delayed", minutes: Number(key) };
}

function ItemRow({ item, disabled, onChange }: { item: StartupItem; disabled: boolean; onChange: (mode: StartupMode) => void }) {
  const text = t.startup;
  const { mode } = item;
  const delays = item.canDelay ? DELAYS : [];
  // A delay set by hand in Task Scheduler still has to be shown.
  if (mode.kind === "delayed" && !delays.includes(mode.minutes)) delays.push(mode.minutes);
  const isOnce = item.source === "runOnceUser" || item.source === "runOnceMachine";
  const details = [item.publisher, text.sources[item.source]].filter(Boolean).join(" · ");

  return (
    <div className="flex items-center justify-between gap-6 px-4 py-2.5">
      <div className="min-w-0">
        <div className="flex flex-wrap items-center gap-x-2">
          <span className="font-medium break-all">{item.name}</span>
          {item.risk !== "SAFE" && <span title={text.caution}><RiskBadge risk={item.risk} /></span>}
          {item.isMissing && <span className="text-[13px] text-warn">{text.missing}</span>}
        </div>
        <div className="text-[13px] text-muted">{details}</div>
        <div title={item.command} className="truncate font-mono text-xs text-muted select-text">{item.command}</div>
      </div>
      {item.canChange ? (
        <Select disabled={disabled} aria-label={text.modeOf(item.name)} value={modeKey(mode)} className="w-44 shrink-0"
          onChange={(e) => onChange(parseMode(e.target.value))}>
          <option value="on">{text.on}</option>
          {delays.map((n) => <option key={n} value={n}>{text.delayed(n)}</option>)}
          <option value="off">{text.off}</option>
        </Select>
      ) : (
        <span className="w-44 shrink-0 text-right text-[13px] text-muted">
          {isOnce ? text.once : item.source === "shellExtension" ? text.blockedForAll : text.readOnly}
        </span>
      )}
    </div>
  );
}
