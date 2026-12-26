import { useEffect, useState } from "react";
import { TweakToggles } from "../../components/TweakToggles";
import { List, PageHeader, RiskBadge, Row, Section, Toggle } from "../../components/ui";
import type { Adapter } from "../../lib/bindings/Adapter";
import { api, errorText, expectApplied } from "../../lib/ipc";
import { useTweaks } from "../../lib/useTweaks";
import { useApp } from "../../stores/app";
import { t } from "../../strings/en";
import { PingTest } from "./PingTest";

export function NetworkPage() {
  const { history, run, setNotice } = useApp();
  const { items, ...actions } = useTweaks("network");
  const [adapters, setAdapters] = useState<Adapter[]>([]);
  const text = t.network;
  useEffect(() => {
    api.networkAdapters().then(setAdapters, (e: unknown) => setNotice({ kind: "error", text: errorText(e) }));
  }, [history, setNotice]);

  return (
    <>
      <PageHeader title={t.modules.network.name}>{t.modules.network.summary}</PageHeader>
      <PingTest gateway={adapters[0]?.gateway} />

      <Section title={text.settings} hint={text.settingsHint}>
        <List>
          {items && <TweakToggles items={items} {...actions} />}
          {adapters.map((adapter) => (
            <Toggle key={adapter.id} checked={adapter.acknowledgesAtOnce} disabled={actions.busy}
              label={<span className="flex flex-wrap items-center gap-x-2"><span className="font-medium">{text.acknowledge(adapter.name)}</span><RiskBadge risk="EXPERT" /></span>}
              hint={<><span className="block max-w-[60ch]">{text.acknowledgeHint}</span><span className="block">{[adapter.description, t.tweak.all, t.history.requires.reboot].join(" · ")}</span></>}
              onChange={(on) => run(() => expectApplied(api.setAcknowledge(adapter.id, on)))} />
          ))}
          {adapters.length === 0 && <Row label={<span className="text-muted">{text.noAdapter}</span>} />}
        </List>
      </Section>
    </>
  );
}
