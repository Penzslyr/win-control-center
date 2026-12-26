import { useState } from "react";
import { TweakHint, TweakLabel } from "../../components/TweakLabel";
import { Button, ConfirmDialog, List, PageHeader, Row, Section } from "../../components/ui";
import type { TweakInfo } from "../../lib/bindings/TweakInfo";
import { formatState, tweakName } from "../../lib/format";
import { api } from "../../lib/ipc";
import { useTweaks } from "../../lib/useTweaks";
import { useApp } from "../../stores/app";
import { t } from "../../strings/en";

export function Debloat() {
  const { items, busy, turnOn, turnOff } = useTweaks("debloat");
  const run = useApp((s) => s.run);
  const [removing, setRemoving] = useState<TweakInfo | null>(null);
  const text = t.debloat;
  const apps = items?.filter((i) => i.target.kind === "app") ?? [];
  const services = items?.filter((i) => i.target.kind === "service") ?? [];

  return (
    <>
      <PageHeader title={t.modules.debloat.name}>{t.modules.debloat.summary}</PageHeader>
      {!items && <p className="text-muted">{t.common.loading}</p>}
      {items && (
        <Section title={text.apps} hint={text.appsHint}>
          {apps.length === 0 ? <p className="text-muted">{text.noApps}</p> : (
            <List>
              {apps.map((item) => (
                <Row key={item.id} label={<TweakLabel item={item} />} hint={<TweakHint item={item} />}>
                  {item.state === "on" ? (
                    <>
                      <span className="text-muted">{text.removed}</span>
                      <Button disabled={busy} onClick={() => run(() => api.openStore(item.id))}>{text.openStore}</Button>
                      <Button disabled={busy} onClick={() => turnOff(item.id)}>{text.restore}</Button>
                    </>
                  ) : <Button disabled={busy} onClick={() => setRemoving(item)}>{text.remove}</Button>}
                </Row>
              ))}
            </List>
          )}
        </Section>
      )}
      {services.length > 0 && (
        <Section title={text.services} hint={text.servicesHint}>
          <List>
            {services.map((item) => (
              <Row key={item.id} label={<TweakLabel item={item} />} hint={<TweakHint item={item} extra={formatState(item.current, item.target)} />}>
                {item.state === "on"
                  ? <Button disabled={busy || !item.canTurnOff} onClick={() => turnOff(item.id)}>{text.turnOn}</Button>
                  : <Button disabled={busy} onClick={() => turnOn(item.id)}>{text.turnOff}</Button>}
              </Row>
            ))}
          </List>
        </Section>
      )}
      {removing && (
        <ConfirmDialog danger title={text.removeTitle(tweakName(removing.id))} body={text.removeBody} confirm={text.remove}
          onConfirm={() => { setRemoving(null); void turnOn(removing.id); }} onCancel={() => setRemoving(null)} />
      )}
    </>
  );
}
