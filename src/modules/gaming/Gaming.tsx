import { useCallback, useEffect, useId, useState, type FormEvent } from "react";
import { ExeInput, parseExe } from "../../components/ExeInput";
import { TweakToggles } from "../../components/TweakToggles";
import { Button, List, PageHeader, RemoveButton, Row, Section, Select, Toggle } from "../../components/ui";
import type { GameRule } from "../../lib/bindings/GameRule";
import type { GameRules } from "../../lib/bindings/GameRules";
import { api, errorText, type GamingState } from "../../lib/ipc";
import { useTweaks } from "../../lib/useTweaks";
import { useApp } from "../../stores/app";
import { t } from "../../strings/en";

export function Gaming() {
  const { settings, history, busy, run, updateSettings, setNotice } = useApp();
  const { items, ...actions } = useTweaks("gaming");
  const [state, setState] = useState<GamingState | null>(null);
  const text = t.gaming;
  const load = useCallback(async () => {
    try {
      setState(await api.gamingState());
    } catch (e) {
      setNotice({ kind: "error", text: errorText(e) });
    }
  }, [setNotice]);
  useEffect(() => void load(), [load, history]);
  useEffect(() => api.onGamingChanged(() => void load()), [load]);

  if (!settings || !state) return <PageHeader title={t.modules.gaming.name}>{t.common.loading}</PageHeader>;
  const rules = settings.gaming;
  const setRules = (patch: Partial<GameRules>) => updateSettings({ gaming: { ...rules, ...patch } }).then(load);
  const setGame = (rule: GameRule, patch: Partial<GameRule>) => setRules({ games: rules.games.map((g) => (g === rule ? { ...g, ...patch } : g)) });
  const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();
  const isPaused = state.services.some((s) => s.state === "paused");
  const canPause = state.services.some((s) => s.state === "running");

  return (
    <>
      <PageHeader title={t.modules.gaming.name}>{t.modules.gaming.summary}</PageHeader>

      <Section title={text.profiles} hint={text.profilesHint}>
        <List>
          <Toggle label={text.enable} checked={rules.enabled} onChange={(enabled) => setRules({ enabled })} />
          {rules.games.length === 0 && <Row label={<span className="text-muted">{text.noGames}</span>} />}
          {rules.games.map((rule) => {
            const running = state.session.games.find((g) => same(g.exe, rule.exe));
            const status = running && (running.error ? text.failed(running.error) : text.running);
            return (
              <Row key={rule.exe} label={rule.exe} hint={status && <span className={running.error ? "text-warn" : "text-accent"}>{status}</span>}>
                <Select aria-label={text.priorityOf(rule.exe)} value={rule.priority} onChange={(e) => setGame(rule, { priority: e.target.value as GameRule["priority"] })}>
                  {Object.entries(text.priority).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
                </Select>
                <Select aria-label={text.coresOf(rule.exe)} value={rule.cores} onChange={(e) => setGame(rule, { cores: e.target.value as GameRule["cores"] })}>
                  <option value="unchanged">{text.cores.unchanged}</option>
                  {(state.cores.onePerCore || rule.cores === "onePerCore") && <option value="onePerCore">{text.cores.onePerCore}</option>}
                  {(state.cores.performance || rule.cores === "performance") && <option value="performance">{text.cores.performance}</option>}
                </Select>
                <RemoveButton label={text.remove(rule.exe)} onClick={() => setRules({ games: rules.games.filter((g) => g !== rule) })} />
              </Row>
            );
          })}
          <AddProgram button={text.addGame} existing={rules.games.map((g) => g.exe)}
            onAdd={(exe) => setRules({ games: [...rules.games, { exe, priority: "unchanged", cores: "unchanged" }] })} />
        </List>
        <p className="mt-2 max-w-[65ch] text-[13px] text-muted">{text.profilesNote}</p>
        {rules.enabled && !settings.closeToTray && <p className="mt-2 text-[13px] text-warn">{t.power.keepRunning}</p>}
      </Section>

      <Section title={text.slowed} hint={text.slowedHint}>
        <List>
          {rules.slowed.length === 0 && <Row label={<span className="text-muted">{text.noSlowed}</span>} />}
          {rules.slowed.map((exe) => (
            <Row key={exe} label={exe} hint={state.session.slowed.some((s) => same(s, exe)) ? <span className="text-accent">{text.slowedNow}</span> : undefined}>
              <RemoveButton label={text.keepFast(exe)} onClick={() => setRules({ slowed: rules.slowed.filter((s) => s !== exe) })} />
            </Row>
          ))}
          <AddProgram button={text.addSlowed} existing={rules.slowed} refused={state.neverSlowed} onAdd={(exe) => setRules({ slowed: [...rules.slowed, exe] })} />
        </List>
      </Section>

      <Section title={text.services} hint={text.servicesHint}
        actions={(
          <>
            {canPause && <Button disabled={busy} onClick={() => run(() => api.pauseServices(true))}>{text.pause}</Button>}
            {isPaused && <Button disabled={busy} onClick={() => run(() => api.pauseServices(false))}>{text.resume}</Button>}
          </>
        )}>
        <List>
          {state.services.map((s) => (
            <Row key={s.name} label={text.serviceNames[s.name] ?? s.name}>
              <span className={s.state === "paused" ? "font-medium text-accent" : "text-muted"}>{text.serviceState[s.state]}</span>
            </Row>
          ))}
        </List>
      </Section>

      <Section title={text.settings}>
        <List>{items && <TweakToggles items={items} {...actions} />}</List>
      </Section>
    </>
  );
}

function AddProgram({ button, existing, refused = [], onAdd }: { button: string; existing: string[]; refused?: string[]; onAdd: (exe: string) => void }) {
  const [exe, setExe] = useState("");
  const [error, setError] = useState("");
  const id = useId();
  const submit = (e: FormEvent) => {
    e.preventDefault();
    const parsed = parseExe(exe, existing);
    if ("error" in parsed) return setError(parsed.error);
    if (refused.includes(parsed.exe.toLowerCase())) return setError(t.gaming.neverSlowed);
    onAdd(parsed.exe);
    setExe("");
    setError("");
  };
  return (
    <form onSubmit={submit} className="px-4 py-3">
      <div className="flex flex-wrap items-end gap-3">
        <ExeInput value={exe} error={error} errorId={id} onChange={(value) => { setExe(value); setError(""); }} />
        <Button type="submit">{button}</Button>
      </div>
      <p id={id} role="status" className="text-[13px] text-danger empty:hidden">{error}</p>
    </form>
  );
}
