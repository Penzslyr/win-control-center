import { useState } from "react";
import { Button, ConfirmDialog, List, PageHeader, PickDialog, Row, type PickItem } from "../../components/ui";
import type { RestorePoint } from "../../lib/bindings/RestorePoint";
import type { RevertReport } from "../../lib/bindings/RevertReport";
import { activeOperations } from "../../lib/history";
import { actionName, formatTime, operationName, tweakName } from "../../lib/format";
import { api, expectApplied } from "../../lib/ipc";
import { useApp } from "../../stores/app";
import { t, tweakText } from "../../strings/en";

type Question = { kind: "revert" } | { kind: "conflict"; items: string[] } | { kind: "defaults"; items: string[] } | { kind: "quick"; items: PickItem[] };

export function Dashboard() {
  const { history, snapshot, busy, run, setNotice } = useApp();
  const [question, setQuestion] = useState<Question | null>(null);
  const [latest, setLatest] = useState<RestorePoint | null | undefined>(undefined);
  const active = [...new Map(activeOperations(history).map((o) => [o.tweakId, operationName(o)])).values()];
  // A damaged record may belong to a change that is still in effect.
  const canRevert = active.length > 0 || (history?.unreadable.length ?? 0) > 0;

  const report = (result: RevertReport | undefined) => {
    if (!result) return;
    const conflicts = [...new Set(result.conflicts)].map(tweakName);
    if (result.failures.length > 0) {
      setNotice({ kind: "error", text: [t.revert.failures, ...result.failures].join(" ") });
    } else if (result.reverted > 0) {
      setNotice({ kind: "ok", text: t.revert.done(result.reverted) });
    }
    if (conflicts.length > 0) setQuestion({ kind: "conflict", items: conflicts });
  };
  const revert = async (force: boolean) => {
    setQuestion(null);
    report(await run(() => api.revertAll(force)));
  };
  const askDefaults = async () => {
    const ids = await run(api.nonDefault);
    if (!ids) return;
    if (ids.length === 0) setNotice({ kind: "ok", text: t.defaults.none });
    else setQuestion({ kind: "defaults", items: ids.map(tweakName) });
  };
  const restoreDefaults = async () => {
    setQuestion(null);
    const changes = await run(api.restoreDefaults);
    if (!changes) return;
    const ok = changes.every((c) => c.status === "applied");
    setNotice({ kind: ok ? "ok" : "error", text: ok ? t.defaults.done : t.defaults.partly });
  };
  const askQuick = async () => {
    const tweaks = await run(api.tweaks);
    if (!tweaks) return;
    const items = tweaks
      .filter((i) => i.risk === "SAFE" && i.reversibility === "FULL" && i.state === "off")
      .map((i) => ({ id: i.id, label: actionName(i), hint: tweakText(i.id)?.description, checked: true }));
    if (items.length === 0) setNotice({ kind: "ok", text: t.tweak.allOn });
    else setQuestion({ kind: "quick", items });
  };
  const quickOptimize = async (ids: string[]) => {
    setQuestion(null);
    if (await run(() => expectApplied(api.applyTweaks(ids, "quickOptimize")))) setNotice({ kind: "ok", text: t.tweak.applied(ids.length) });
  };
  const checkRestorePoint = async () => {
    const points = await run(api.listRestorePoints);
    if (points) setLatest(points[0] ?? null);
  };

  const facts = t.dashboard;
  return (
    <>
      <PageHeader title={t.modules.dashboard.name}>{t.app.tagline}</PageHeader>

      <section className="mb-8 rounded-lg border border-line bg-panel p-6">
        <p className="font-display text-3xl font-semibold tabular-nums">{active.length > 0 ? facts.active(active.length) : facts.clean}</p>
        <p className="mt-1 text-muted">{active.length > 0 ? facts.activeDetail : facts.cleanDetail}</p>
        <div className="mt-5 flex flex-wrap gap-2">
          <Button variant="primary" disabled={busy} aria-describedby="quick-optimize-note" onClick={askQuick}>{facts.quickOptimize}</Button>
          <Button disabled={busy || !canRevert} onClick={() => setQuestion({ kind: "revert" })}>{t.revert.button}</Button>
          <Button disabled={busy} onClick={askDefaults}>{t.defaults.button}</Button>
        </div>
        <p id="quick-optimize-note" className="mt-3 text-[13px] text-muted">{facts.quickOptimizeHint}</p>
      </section>

      <List>
        <Row label={facts.restorePoint} hint={latest === undefined ? facts.restorePointHidden : latest?.description}>
          {latest === undefined
            ? <Button disabled={busy} onClick={checkRestorePoint}>{facts.check}</Button>
            : latest ? formatTime(latest.createdAt) : facts.restorePointNone}
        </Row>
        <Row label={facts.powerPlan}>{snapshot ? (snapshot.powerPlan ?? facts.unknown) : t.common.loading}</Row>
        <Row label={facts.startup}>{snapshot?.disabledStartup ?? t.common.loading}</Row>
        <Row label={facts.services} hint={facts.servicesHint}>{snapshot?.disabledServices ?? t.common.loading}</Row>
        <Row label={facts.windows}>{snapshot ? facts.windowsValue(snapshot.system.edition, snapshot.system.osBuild) : t.common.loading}</Row>
      </List>

      {question?.kind === "revert" && (
        <ConfirmDialog title={t.revert.title} body={t.revert.body} items={active} confirm={t.revert.confirm}
          onConfirm={() => revert(false)} onCancel={() => setQuestion(null)} />
      )}
      {question?.kind === "conflict" && (
        <ConfirmDialog danger title={t.revert.conflictTitle} body={t.revert.conflictBody} items={question.items}
          confirm={t.revert.overwrite} cancel={t.revert.keepThem} onConfirm={() => revert(true)} onCancel={() => setQuestion(null)} />
      )}
      {question?.kind === "quick" && (
        <PickDialog title={t.tweak.quickTitle} body={t.tweak.quickBody} items={question.items} confirm={t.tweak.apply}
          onConfirm={quickOptimize} onCancel={() => setQuestion(null)} />
      )}
      {question?.kind === "defaults" && (
        <ConfirmDialog title={t.defaults.title} body={t.defaults.body} items={question.items} confirm={t.defaults.confirm}
          onConfirm={restoreDefaults} onCancel={() => setQuestion(null)} />
      )}
    </>
  );
}
