import { useId, useState } from "react";
import { ChevronDown } from "lucide-react";
import { modules } from "../../app/modules";
import { Button, RiskBadge, StatusText } from "../../components/ui";
import type { ChangeSet } from "../../lib/bindings/ChangeSet";
import type { Operation } from "../../lib/bindings/Operation";
import { formatState, formatTarget, formatTime, operationName } from "../../lib/format";
import { isActive } from "../../lib/history";
import { api } from "../../lib/ipc";
import { useApp } from "../../stores/app";
import { t } from "../../strings/en";

function sourceName(change: ChangeSet): string {
  const { module } = change.origin;
  if (module === "selftest") return t.history.selftest;
  const known = modules.find((m) => m.id === module);
  return known ? t.modules[known.id].name : t.history.multiple;
}

export function ChangeRow({ change }: { change: ChangeSet }) {
  const { busy, run } = useApp();
  const [open, setOpen] = useState(false);
  const details = useId();
  const canUndo = change.operations.some(isActive);
  const hasConflict = change.operations.some((o) => o.status === "conflict");
  const tweaks = [...new Set(change.operations.map((o) => o.tweakId))];
  const undo = (tweakId: string | null, force: boolean) => run(async () => {
    const result = await api.rollback(change.scope, change.id, tweakId, force);
    // Conflicts get their own button; anything else that is still active has failed.
    const failed = result.operations.find((o) => (o.status === "applied" || o.status === "pending") && o.error && (!tweakId || o.tweakId === tweakId));
    if (failed?.error) throw new Error(failed.error);
  });
  const { restorePoint } = change;
  const labels = [...new Set(change.operations.flatMap((o) => o.label ?? []))];

  return (
    <div>
      <div className="flex items-center gap-4 py-2.5 pr-3 pl-4">
        <button type="button" aria-expanded={open} aria-controls={details} onClick={() => setOpen(!open)}
          title={open ? t.history.hideDetails : t.history.showDetails}
          className="flex min-w-0 flex-1 items-center gap-3 rounded text-left">
          <ChevronDown size={16} className={`shrink-0 text-muted transition-transform motion-reduce:transition-none ${open ? "" : "-rotate-90"}`} />
          <span className="min-w-0">
            <span className="block truncate font-medium">{sourceName(change)}{labels.length > 0 && `: ${labels.join(", ")}`}</span>
            <span className="block text-[13px] text-muted">
              {formatTime(change.createdAt)} · {change.scope === "machine" ? t.history.machine : t.history.user}
            </span>
          </span>
        </button>
        <StatusText status={hasConflict ? "conflict" : change.status} />
        {canUndo && <Button disabled={busy} onClick={() => undo(null, false)}>{t.history.undo}</Button>}
      </div>
      {open && (
        <div id={details} className="space-y-4 border-t border-line py-4 pr-4 pl-11">
          {restorePoint.sequenceNumber !== null && <p className="text-muted">{t.history.restorePoint(restorePoint.sequenceNumber)}</p>}
          {restorePoint.error && <p className="text-warn">{t.history.restorePointFailed(restorePoint.error)}</p>}
          {tweaks.map((id) => {
            const ops = change.operations.filter((o) => o.tweakId === id);
            const first = ops[0];
            if (!first) return null;
            const conflict = ops.some((o) => o.status === "conflict");
            return (
              <div key={id}>
                <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                  <span className="font-medium">{operationName(first)}</span>
                  <RiskBadge risk={first.risk} />
                  {conflict
                    ? <Button variant="danger" disabled={busy} onClick={() => undo(id, true)}>{t.history.overwrite}</Button>
                    : tweaks.length > 1 && ops.some(isActive) && <Button variant="quiet" disabled={busy} onClick={() => undo(id, false)}>{t.history.undoItem}</Button>}
                </div>
                {first.requires !== "none" && <p className="text-[13px] text-muted">{t.history.requires[first.requires]}</p>}
                {ops.map((op) => <OperationDetails key={op.seq} op={op} />)}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}

function OperationDetails({ op }: { op: Operation }) {
  return (
    <div className="mt-2 text-[13px] select-text">
      <p className="font-mono text-xs break-all">{formatTarget(op.target)}</p>
      <dl className="mt-1 grid grid-cols-[auto_1fr] gap-x-4 text-muted">
        <dt>{t.history.before}</dt>
        <dd className="break-all text-ink">{formatState(op.before, op.target)}</dd>
        <dt>{t.history.after}</dt>
        <dd className="break-all text-ink">{formatState(op.after, op.target)}</dd>
      </dl>
      {op.error && <p className="mt-1 text-warn">{op.error}</p>}
    </div>
  );
}
