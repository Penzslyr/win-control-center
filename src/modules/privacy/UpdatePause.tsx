import { useEffect, useState } from "react";
import { Button, Row, Select } from "../../components/ui";
import { formatTime } from "../../lib/format";
import { api, errorText, expectApplied } from "../../lib/ipc";
import { useApp } from "../../stores/app";
import { t } from "../../strings/en";

export function UpdatePause() {
  const { history, busy, run, setNotice } = useApp();
  const [until, setUntil] = useState<string | null>(null);
  const [weeks, setWeeks] = useState(1);
  const text = t.updates;
  useEffect(() => {
    api.updatesPausedUntil().then(setUntil, (e: unknown) => setNotice({ kind: "error", text: errorText(e) }));
  }, [history, setNotice]);

  return (
    <Row label={<span className="font-medium">{until ? text.pausedUntil(formatTime(until)) : text.pause}</span>}
      hint={<span className="block max-w-[60ch]">{text.hint}</span>}>
      <Select aria-label={text.length} value={weeks} disabled={busy} onChange={(e) => setWeeks(Number(e.target.value))}>
        {[1, 2, 3, 4, 5].map((n) => <option key={n} value={n}>{text.weeks(n)}</option>)}
      </Select>
      <Button disabled={busy} onClick={() => run(() => expectApplied(api.pauseUpdates(weeks)))}>{until ? text.change : text.start}</Button>
      {until && <Button disabled={busy} onClick={() => run(() => expectApplied(api.pauseUpdates(null)))}>{text.resume}</Button>}
    </Row>
  );
}
