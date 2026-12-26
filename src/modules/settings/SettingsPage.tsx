import { useEffect, useState } from "react";
import { Check, X } from "lucide-react";
import { alwaysVisible, modules } from "../../app/modules";
import { Button, List, PageHeader, Row, Section, Select, Toggle } from "../../components/ui";
import type { Scope } from "../../lib/bindings/Scope";
import type { SelfTestResult } from "../../lib/bindings/SelfTestResult";
import type { Theme } from "../../lib/bindings/Theme";
import { api, expectApplied } from "../../lib/ipc";
import { useApp } from "../../stores/app";
import { t } from "../../strings/en";
import packageInfo from "../../../package.json";

export function SettingsPage() {
  const { settings, updateSettings } = useApp();
  const text = t.settings;
  if (!settings) return <PageHeader title={t.modules.settings.name}>{t.common.loading}</PageHeader>;

  const hidden = settings.hiddenModules;
  const setVisible = (id: string, visible: boolean) =>
    updateSettings({ hiddenModules: visible ? hidden.filter((m) => m !== id) : [...hidden, id] });

  return (
    <>
      <PageHeader title={t.modules.settings.name} />
      <Section title={text.appearance}>
        <List>
          <Row label={<label htmlFor="theme">{text.theme}</label>}>
            <Select id="theme" value={settings.theme} onChange={(e) => updateSettings({ theme: e.target.value as Theme })}>
              {Object.entries(text.themes).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
            </Select>
          </Row>
        </List>
      </Section>

      <Section title={text.modules} hint={text.modulesBody}>
        <List>
          {modules.filter((m) => !alwaysVisible.includes(m.id)).map(({ id }) => (
            <Toggle key={id} label={t.modules[id].name} checked={!hidden.includes(id)} onChange={(on) => setVisible(id, on)} />
          ))}
        </List>
      </Section>

      <Section title={text.behavior}>
        <List>
          <Toggle label={text.tray} hint={text.trayHint} checked={settings.closeToTray} onChange={(closeToTray) => updateSettings({ closeToTray })} />
          <Autostart />
          <Toggle label={text.powerWatcher} hint={text.powerWatcherHint} checked={settings.power.enabled && !hidden.includes("power")}
            onChange={(enabled) => updateSettings({
              power: { ...settings.power, enabled },
              hiddenModules: enabled ? hidden.filter((m) => m !== "power") : hidden,
            })} />
          <Toggle label={text.gameWatcher} hint={text.gameWatcherHint} checked={settings.gaming.enabled && !hidden.includes("gaming")}
            onChange={(enabled) => updateSettings({
              gaming: { ...settings.gaming, enabled },
              hiddenModules: enabled ? hidden.filter((m) => m !== "gaming") : hidden,
            })} />
        </List>
      </Section>

      <Section title={text.safety}>
        <List>
          <Toggle label={text.restorePoint} hint={text.restorePointHint} checked={settings.restorePointBeforeChanges}
            onChange={(restorePointBeforeChanges) => updateSettings({ restorePointBeforeChanges })} />
          <SelfTest />
        </List>
      </Section>

      <Section title={text.about}>
        <List><Row label={text.version(packageInfo.version)} hint={text.privacy} /></List>
      </Section>
    </>
  );
}

function Autostart() {
  const { run } = useApp();
  const [on, setOn] = useState(false);
  useEffect(() => void api.autostart().then(setOn, () => setOn(false)), []);
  const change = async (wanted: boolean) => {
    await run(() => expectApplied(api.setAutostart(wanted)));
    setOn(await api.autostart());
  };
  return <Toggle label={t.settings.autostart} hint={t.settings.autostartHint} checked={on} onChange={change} />;
}

function SelfTest() {
  const { busy, run } = useApp();
  const [results, setResults] = useState<SelfTestResult[]>([]);
  const text = t.settings;
  const test = async (scope: Scope) => {
    setResults([]);
    setResults((await run(() => api.selfTest(scope))) ?? []);
  };
  return (
    <div>
      <Row label={text.selfTest} hint={text.selfTestHint}>
        <Button disabled={busy} onClick={() => test("user")}>{text.testUser}</Button>
        <Button disabled={busy} onClick={() => test("machine")}>{text.testMachine}</Button>
      </Row>
      <ul role="status" className="px-4">
        {results.map(({ step, ok, detail }) => (
          <li key={step} className="flex items-start gap-2 pb-2 last:pb-4">
            {ok ? <Check size={17} className="mt-0.5 shrink-0 text-ok" /> : <X size={17} className="mt-0.5 shrink-0 text-danger" />}
            <span>{text.steps[step]}{detail && <span className="block text-[13px] text-muted">{detail}</span>}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}
