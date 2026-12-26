import { useEffect, useId, useState, type FormEvent } from "react";
import { Button, List, Row, Section } from "../../components/ui";
import type { PingReport } from "../../lib/bindings/PingReport";
import type { PingStats } from "../../lib/bindings/PingStats";
import { formatMs, formatTime } from "../../lib/format";
import { api } from "../../lib/ipc";
import { useApp } from "../../stores/app";
import { t } from "../../strings/en";

const PUBLIC_TARGET = "1.1.1.1";

export function PingTest({ gateway }: { gateway: string | undefined }) {
  const { busy, run } = useApp();
  const [report, setReport] = useState<PingReport | null>(null);
  const [host, setHost] = useState(PUBLIC_TARGET);
  const [measuring, setMeasuring] = useState(false);
  const id = useId();
  const text = t.ping;
  useEffect(() => {
    void api.pingReport().then((saved) => {
      if (!saved) return;
      setReport(saved);
      setHost(saved.host);
    }, () => {});
  }, []);

  const measure = async (e: FormEvent) => {
    e.preventDefault();
    setMeasuring(true);
    const result = await run(() => api.measurePing(host));
    setMeasuring(false);
    if (result) setReport(result);
  };
  const useLatest = async () => setReport((await run(api.useLatestPing)) ?? report);

  return (
    <Section title={text.title} hint={text.hint}>
      <List>
        <form onSubmit={measure} className="flex flex-wrap items-end gap-3 px-4 py-3">
          <label className="min-w-44 flex-1">
            <span className="mb-1 block text-[13px] text-muted">{text.target}</span>
            <input list={id} value={host} disabled={busy} spellCheck={false} onChange={(e) => setHost(e.target.value)}
              className="min-h-8 w-full rounded-md border border-line bg-panel px-2 disabled:opacity-50" />
            <datalist id={id}>
              <option value={PUBLIC_TARGET}>{text.publicTarget}</option>
              {gateway && <option value={gateway}>{text.router}</option>}
            </datalist>
          </label>
          <Button type="submit" variant="primary" disabled={busy || host.trim() === ""}>{measuring ? text.measuring : text.measure}</Button>
        </form>
        {report && <Result label={text.reference} stats={report.reference} />}
        {report?.latest && <Result label={text.latest} stats={report.latest} />}
        {report && (
          <Row label={report.verdict ? <span className="font-medium">{text.verdict[report.verdict]}</span> : text.next}
            hint={report.verdict && text.verdictHint[report.verdict]}>
            {report.latest && <Button disabled={busy} onClick={useLatest}>{text.useLatest}</Button>}
          </Row>
        )}
      </List>
      <p className="mt-2 max-w-[65ch] text-[13px] text-muted">{text.limits}</p>
    </Section>
  );
}

function Result({ label, stats }: { label: string; stats: PingStats }) {
  const text = t.ping;
  const values = [
    [text.ping, formatMs(stats.ping)],
    [text.jitter, formatMs(stats.jitter)],
    [text.lost, `${Math.round((stats.lost / stats.sent) * 100)}%`],
  ];
  return (
    <Row label={label} hint={formatTime(stats.takenAt)}>
      <dl className="flex gap-6">
        {values.map(([name, value]) => (
          <div key={name} className="min-w-16"><dt className="text-[13px] text-muted">{name}</dt><dd>{value}</dd></div>
        ))}
      </dl>
    </Row>
  );
}
