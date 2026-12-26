import { useCallback, useEffect, useId, useState, type FormEvent } from "react";
import { ExeInput, parseExe } from "../../components/ExeInput";
import { Button, List, PageHeader, RemoveButton, Row, Section, Select, Toggle } from "../../components/ui";
import type { PowerPlan } from "../../lib/bindings/PowerPlan";
import type { PowerRules } from "../../lib/bindings/PowerRules";
import type { PowerState } from "../../lib/bindings/PowerState";
import { api, errorText, expectApplied } from "../../lib/ipc";
import { planLabels } from "../../lib/plans";
import { useApp } from "../../stores/app";
import { t } from "../../strings/en";

export function Power() {
  const { settings, history, busy, run, updateSettings, setNotice } = useApp();
  const [state, setState] = useState<PowerState | null>(null);
  const text = t.power;
  const rules = settings?.power;

  const load = useCallback(async () => {
    try {
      setState(await api.powerState());
    } catch (e) {
      setNotice({ kind: "error", text: errorText(e) });
    }
  }, [setNotice]);
  useEffect(() => void load(), [load, history]);
  useEffect(() => api.onPowerChanged(() => void load()), [load]);

  if (!state || !settings || !rules) {
    return <PageHeader title={t.modules.power.name}>{t.common.loading}</PageHeader>;
  }
  const labels = planLabels(state.plans);
  const setRules = (patch: Partial<PowerRules>) => updateSettings({ power: { ...rules, ...patch } }).then(load);

  return (
    <>
      <PageHeader title={t.modules.power.name}>{t.modules.power.summary}</PageHeader>

      <Section title={text.plans}>
        <List>
          {state.plans.map((plan) => {
            const isActive = plan.id === state.active;
            return (
              <Row key={plan.id} label={labels.get(plan.id)} hint={isActive && state.isSwitched ? text.heldByRule : undefined}>
                {isActive
                  ? <span className="font-medium text-accent">{text.active}</span>
                  : <Button disabled={busy} onClick={() => run(() => expectApplied(api.usePowerPlan(plan.id)))}>{text.use}</Button>}
              </Row>
            );
          })}
        </List>
      </Section>

      <Section title={text.rules} hint={text.rulesHint}>
        <List>
          <Toggle label={text.enable} checked={rules.enabled} onChange={(enabled) => setRules({ enabled })} />
          {state.hasBattery ? (
            <>
              <SourceRow label={text.onCharger} plans={state.plans} labels={labels} value={rules.onCharger} onChange={(onCharger) => setRules({ onCharger })} />
              <SourceRow label={text.onBattery} plans={state.plans} labels={labels} value={rules.onBattery} onChange={(onBattery) => setRules({ onBattery })} />
            </>
          ) : <Row label={<span className="text-muted">{text.noBattery}</span>} />}
        </List>
        {rules.enabled && !settings.closeToTray && <p className="mt-2 text-[13px] text-warn">{text.keepRunning}</p>}
      </Section>

      <Section title={text.apps} hint={text.appsHint}>
        <List>
          {rules.apps.length === 0 && <Row label={<span className="text-muted">{text.noApps}</span>} />}
          {rules.apps.map((rule) => (
            <Row key={rule.exe} label={rule.exe}>
              <span className={labels.has(rule.plan) ? "" : "text-warn"}>{labels.get(rule.plan) ?? text.missingPlan}</span>
              <RemoveButton label={text.remove(rule.exe)} onClick={() => setRules({ apps: rules.apps.filter((r) => r !== rule) })} />
            </Row>
          ))}
          <AddRule plans={state.plans} labels={labels} existing={rules.apps.map((r) => r.exe)}
            onAdd={(exe, plan) => setRules({ apps: [...rules.apps, { exe, plan }] })} />
        </List>
      </Section>
    </>
  );
}

type Labels = Map<string, string>;

function PlanOptions({ plans, labels }: { plans: PowerPlan[]; labels: Labels }) {
  return plans.map((p) => <option key={p.id} value={p.id}>{labels.get(p.id)}</option>);
}

function SourceRow({ label, plans, labels, value, onChange }: {
  label: string; plans: PowerPlan[]; labels: Labels; value: string | null; onChange: (plan: string | null) => void;
}) {
  const id = useId();
  return (
    <Row label={<label htmlFor={id}>{label}</label>}>
      <Select id={id} value={value ?? ""} onChange={(e) => onChange(e.target.value || null)} className="max-w-72">
        <option value="">{t.power.noChange}</option>
        <PlanOptions plans={plans} labels={labels} />
      </Select>
    </Row>
  );
}

function AddRule({ plans, labels, existing, onAdd }: { plans: PowerPlan[]; labels: Labels; existing: string[]; onAdd: (exe: string, plan: string) => void }) {
  const [exe, setExe] = useState("");
  const [plan, setPlan] = useState(plans[0]?.id ?? "");
  const [error, setError] = useState("");
  const id = useId();
  const text = t.power;

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const parsed = parseExe(exe, existing);
    if ("error" in parsed) return setError(parsed.error);
    onAdd(parsed.exe, plan);
    setExe("");
    setError("");
  };

  return (
    <form onSubmit={submit} className="px-4 py-3">
      <div className="flex flex-wrap items-end gap-3">
        <ExeInput value={exe} error={error} errorId={`${id}-error`} onChange={(value) => { setExe(value); setError(""); }} />
        <label className="min-w-44 flex-1">
          <span className="mb-1 block text-[13px] text-muted">{text.plan}</span>
          <Select value={plan} onChange={(e) => setPlan(e.target.value)} className="w-full"><PlanOptions plans={plans} labels={labels} /></Select>
        </label>
        <Button type="submit">{text.add}</Button>
      </div>
      <p id={`${id}-error`} role="status" className="text-[13px] text-danger empty:hidden">{error}</p>
    </form>
  );
}
