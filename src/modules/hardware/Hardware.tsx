import { useEffect, useState } from "react";
import { Bar, Button, List, PageHeader, Row, Section } from "../../components/ui";
import type { DriveDetails } from "../../lib/bindings/DriveDetails";
import type { DriveHealth } from "../../lib/bindings/DriveHealth";
import type { PhysicalDrive } from "../../lib/bindings/PhysicalDrive";
import type { Readings } from "../../lib/bindings/Readings";
import type { Throttling } from "../../lib/bindings/Throttling";
import type { Usage } from "../../lib/bindings/Usage";
import { formatBytes, formatTime } from "../../lib/format";
import { api, errorText } from "../../lib/ipc";
import { useApp } from "../../stores/app";
import { t } from "../../strings/en";

const INTERVAL = 2000;
const SHOWN = 10;

export function Hardware() {
  return (
    <>
      <PageHeader title={t.modules.hardware.name}>{t.modules.hardware.summary}</PageHeader>
      <Live />
      <Drives />
      <Slowdowns />
    </>
  );
}

function useReadings() {
  const setNotice = useApp((s) => s.setNotice);
  const [readings, setReadings] = useState<Readings | null>(null);
  useEffect(() => {
    let timer: number | undefined;
    let isOpen = true;
    const read = async () => {
      try {
        // Nothing to update while the window is minimized.
        if (!document.hidden) {
          const next = await api.hardwareReadings();
          if (isOpen) setReadings(next);
        }
        if (isOpen) timer = window.setTimeout(read, INTERVAL);
      } catch (e) {
        if (isOpen) setNotice({ kind: "error", text: errorText(e) });
      }
    };
    void read();
    return () => {
      isOpen = false;
      window.clearTimeout(timer);
      void api.closeHardware();
    };
  }, [setNotice]);
  return readings;
}

function Live() {
  const readings = useReadings();
  const text = t.hardware;
  if (!readings) return <Section title={text.live} hint={text.liveHint}><p className="text-muted">{t.common.loading}</p></Section>;
  const { processor, memory, graphics } = readings;
  const limit = processor.limit === null ? null : Math.round(processor.limit);
  const facts = [
    processor.speed !== null && text.speed((processor.speed / 1000).toFixed(1)),
    limit !== null && (limit < 100 ? text.limited(limit) : text.unlimited),
  ].filter(Boolean).join(" · ");
  return (
    <Section title={text.live} hint={text.liveHint}>
      <List>
        <Meter label={text.processor} hint={[processor.name, facts].filter(Boolean).join(" · ")} share={processor.load === null ? null : processor.load / 100}
          value={processor.load === null ? t.dashboard.unknown : `${Math.round(processor.load)}%`} />
        <UsageMeter label={text.memory} usage={memory} />
        {graphics.map((card, i) => (
          <div key={i} className="divide-y divide-line">
            <Row label={card.name}>{card.temperature === null ? <span className="text-muted">{text.noTemperature}</span> : text.celsius(Math.round(card.temperature))}</Row>
            {card.memory && <UsageMeter label={text.graphicsMemory} usage={card.memory} />}
          </div>
        ))}
      </List>
      <p className="mt-2 max-w-[65ch] text-[13px] text-muted">{text.processorTemperature}</p>
    </Section>
  );
}

function UsageMeter({ label, usage }: { label: string; usage: Usage }) {
  return <Meter label={label} share={usage.used / usage.total} value={t.hardware.of(formatBytes(usage.used), formatBytes(usage.total))} />;
}

function Meter({ label, hint, share, value }: { label: string; hint?: string; share: number | null; value: string }) {
  return (
    <Row label={label} hint={hint}>
      {share !== null && <span className="flex w-28"><Bar share={share} /></span>}
      <span className="w-36">{value}</span>
    </Row>
  );
}

const healthColor: Record<DriveHealth, string> = { healthy: "text-ok", warning: "text-warn", failing: "text-danger", unknown: "text-muted" };

function Drives() {
  const { busy, run, setNotice } = useApp();
  const [drives, setDrives] = useState<PhysicalDrive[] | null>(null);
  const [details, setDetails] = useState<DriveDetails[] | null>(null);
  const text = t.hardware;
  useEffect(() => {
    api.physicalDrives().then(setDrives, (e: unknown) => {
      setDrives([]);
      setNotice({ kind: "error", text: errorText(e) });
    });
  }, [setNotice]);
  const showDetails = async () => setDetails((await run(api.driveDetails)) ?? null);

  return (
    <Section title={text.drives} hint={text.drivesHint}>
      {!drives ? <p className="text-muted">{t.common.loading}</p> : (
        <List>
          {drives.map((drive) => {
            const advice = drive.health === "warning" || drive.health === "failing" ? text.healthHint[drive.health] : null;
            return (
              <Row key={drive.id} label={drive.name} hint={
                <>
                  <span className="block">{[text.kinds[drive.kind], formatBytes(drive.size)].join(" · ")}</span>
                  {details && <span className="block">{describe(details.find((d) => d.id === drive.id))}</span>}
                  {advice && <span className="block text-ink">{advice}</span>}
                </>
              }>
                <span className={`font-medium ${healthColor[drive.health]}`}>{text.health[drive.health]}</span>
              </Row>
            );
          })}
          {!details && drives.length > 0 && <Row label={<span className="text-muted">{text.detailsHint}</span>}><Button disabled={busy} onClick={showDetails}>{text.details}</Button></Row>}
        </List>
      )}
    </Section>
  );
}

function describe(details: DriveDetails | undefined): string {
  const text = t.hardware;
  const parts = details && [
    details.temperature !== null && text.celsius(details.temperature),
    details.wear !== null && text.wear(details.wear),
    details.hoursOn !== null && text.hoursOn(details.hoursOn),
    details.errors !== null && text.errors(details.errors),
  ].filter(Boolean);
  return parts?.length ? parts.join(" · ") : text.noDetails;
}

function Slowdowns() {
  const setNotice = useApp((s) => s.setNotice);
  const [events, setEvents] = useState<Throttling[] | null>(null);
  const text = t.hardware;
  useEffect(() => {
    api.throttling().then(setEvents, (e: unknown) => setNotice({ kind: "error", text: errorText(e) }));
  }, [setNotice]);
  return (
    <Section title={text.throttling} hint={text.throttlingHint}>
      {events && (
        <List>
          {events.length === 0 && <Row label={text.noThrottling} />}
          {events.slice(0, SHOWN).map((e) => <Row key={e.at} label={formatTime(e.at)}>{text.lasted(e.seconds)}</Row>)}
          {events.length > SHOWN && <Row label={<span className="text-muted">{text.more(events.length - SHOWN)}</span>} />}
        </List>
      )}
    </Section>
  );
}
