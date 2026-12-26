import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { Bar, Button, ConfirmDialog, List, PageHeader, PickDialog, Row, Section, type PickItem } from "../../components/ui";
import type { App } from "../../lib/bindings/App";
import type { AppAction } from "../../lib/bindings/AppAction";
import type { AppJob } from "../../lib/bindings/AppJob";
import type { AppQueue } from "../../lib/bindings/AppQueue";
import type { AppTask } from "../../lib/bindings/AppTask";
import { api, errorText } from "../../lib/ipc";
import { useApp } from "../../stores/app";
import { t } from "../../strings/en";

const UNKNOWN = "Unknown";
const field = "min-h-8 w-full rounded-md border border-line bg-panel px-2 disabled:opacity-50";

type Question = { kind: "one"; task: AppTask } | { kind: "many"; action: AppAction; items: PickItem[]; note: string | null };

const versions = (app: App) => {
  const newest = app.available ?? "";
  return app.installed === UNKNOWN ? t.apps.unknownVersion(newest) : t.apps.versions(app.installed ?? "", newest);
};

export function Apps() {
  const setNotice = useApp((s) => s.setNotice);
  const [apps, setApps] = useState<App[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [queue, setQueue] = useState<AppQueue | null>(null);
  const [question, setQuestion] = useState<Question | null>(null);
  const text = t.apps;
  const fail = useCallback((e: unknown) => setNotice({ kind: "error", text: errorText(e) }), [setNotice]);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      setApps(await api.installedApps());
    } catch (e) {
      fail(e);
    }
    setLoading(false);
  }, [fail]);
  useEffect(() => {
    const look = () => void api.appQueue().then(setQueue, fail);
    look();
    return api.onAppsChanged(look);
  }, [fail]);
  const isRunning = queue?.running ?? false;
  // Also runs when the queue has finished, because the versions are different then.
  useEffect(() => {
    if (!isRunning) void load();
  }, [isRunning, load]);

  const open = new Set(queue?.jobs.filter((j) => j.state.kind === "waiting" || j.state.kind === "running").map((j) => j.id));
  // An app that is installed twice is one update.
  const updates = [...new Map(apps?.filter((a) => a.canUpdate).map((a) => [a.id, a])).values()];
  const start = (tasks: AppTask[]) => {
    setQuestion(null);
    void api.startApps(tasks).catch(fail);
  };
  const ask = (app: App, action: AppAction) => setQuestion({ kind: "one", task: { id: app.id, name: app.name, action } });
  const askAll = () => setQuestion({
    kind: "many", action: "update", note: null,
    // Without a known version, an update may only install the same version again.
    items: updates.filter((a) => !open.has(a.id)).map((a) => ({ id: a.id, label: a.name, hint: versions(a), checked: a.installed !== UNKNOWN })),
  });

  return (
    <>
      <PageHeader title={t.modules.winget.name}>{t.modules.winget.summary}</PageHeader>
      {queue && queue.jobs.length > 0 && <Progress queue={queue} />}

      <Section title={text.updates} hint={text.updatesHint} actions={
        <>
          <Button disabled={loading} onClick={load}>{text.refresh}</Button>
          <Button variant="primary" disabled={loading || updates.every((a) => open.has(a.id))} onClick={askAll}>{text.updateAll}</Button>
        </>
      }>
        <div role="status">{loading && <p className="mb-2 text-muted">{text.loading}</p>}</div>
        {apps && (
          <List>
            {updates.length === 0 && <Row label={text.upToDate} />}
            {updates.map((app) => (
              <Row key={app.id} label={app.name} hint={versions(app)}>
                <Button disabled={open.has(app.id)} aria-label={`${text.update} ${app.name}`} onClick={() => ask(app, "update")}>{text.update}</Button>
              </Row>
            ))}
          </List>
        )}
      </Section>

      <Search open={open} onInstall={(app) => ask(app, "install")} />
      {apps && <Installed apps={apps} />}
      {apps && <AppFile apps={apps} onImport={(items, note) => setQuestion({ kind: "many", action: "install", items, note })} />}

      {question?.kind === "one" && (
        <ConfirmDialog title={question.task.action === "update" ? text.askUpdate(question.task.name) : text.askInstall(question.task.name)}
          body={text.terms} confirm={question.task.action === "update" ? text.update : text.install}
          onConfirm={() => start([question.task])} onCancel={() => setQuestion(null)} />
      )}
      {question?.kind === "many" && (
        <PickDialog title={question.action === "update" ? text.updateAllTitle : text.importTitle}
          body={[text.terms, question.note].filter(Boolean).join(" ")} items={question.items}
          confirm={question.action === "update" ? text.updateCount : text.installCount}
          onConfirm={(ids) => start(question.items.filter((i) => ids.includes(i.id)).map((i) => ({ id: i.id, name: i.label, action: question.action })))}
          onCancel={() => setQuestion(null)} />
      )}
    </>
  );
}

function Progress({ queue }: { queue: AppQueue }) {
  const text = t.apps;
  return (
    <Section title={text.queue} hint={queue.running ? text.stopHint : undefined}
      actions={queue.running && <Button onClick={() => void api.stopApps()}>{text.stop}</Button>}>
      {queue.restorePointError && <p className="mb-2 text-warn">{text.restorePointFailed(queue.restorePointError)}</p>}
      <List>{queue.jobs.map((job) => <JobRow key={job.id} job={job} />)}</List>
    </Section>
  );
}

function JobRow({ job: { name, state } }: { job: AppJob }) {
  const text = t.apps;
  switch (state.kind) {
    case "running":
      return (
        <Row label={name}>
          {state.step === "downloading" && <><span className="flex w-28"><Bar share={state.percent / 100} /></span><span className="w-10">{text.percent(state.percent)}</span></>}
          <span>{text.states[state.step]}</span>
        </Row>
      );
    case "failed": return <Row label={name} hint={<span className="select-text">{state.message}</span>}><span className="font-medium text-danger">{text.states.failed}</span></Row>;
    case "done": return <Row label={name}><span className="font-medium text-ok">{state.restart ? text.states.restart : text.states.done}</span></Row>;
    default: return <Row label={name}><span className="text-muted">{text.states[state.kind]}</span></Row>;
  }
}

function Search({ open, onInstall }: { open: Set<string>; onInstall: (app: App) => void }) {
  const setNotice = useApp((s) => s.setNotice);
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<App[] | null>(null);
  const [searching, setSearching] = useState(false);
  const text = t.apps;
  const search = async (e: FormEvent) => {
    e.preventDefault();
    setSearching(true);
    try {
      setResults(await api.searchApps(query));
    } catch (error) {
      setNotice({ kind: "error", text: errorText(error) });
    }
    setSearching(false);
  };
  return (
    <Section title={text.search}>
      <List>
        <form onSubmit={search} className="flex items-end gap-3 px-4 py-3">
          <label className="flex-1">
            <span className="mb-1 block text-[13px] text-muted">{text.searchLabel}</span>
            <input value={query} spellCheck={false} onChange={(e) => setQuery(e.target.value)} className={field} />
          </label>
          <Button type="submit" disabled={searching || query.trim() === ""}>{searching ? text.searching : text.searchButton}</Button>
        </form>
        {results?.length === 0 && <Row label={text.noResults} />}
        {results?.map((app) => (
          <Row key={app.id} label={app.name} hint={[app.id, app.available].filter(Boolean).join(" · ")}>
            {app.installed ? <span className="text-muted">{text.isInstalled}</span>
              : <Button disabled={open.has(app.id)} aria-label={`${text.install} ${app.name}`} onClick={() => onInstall(app)}>{text.install}</Button>}
          </Row>
        ))}
      </List>
    </Section>
  );
}

function Installed({ apps }: { apps: App[] }) {
  const [isShown, setShown] = useState(false);
  const [filter, setFilter] = useState("");
  const text = t.apps;
  const wanted = filter.trim().toLowerCase();
  return (
    <Section title={text.installed} hint={text.installedCount(apps.length, apps.filter((a) => a.available).length)}
      actions={<Button aria-expanded={isShown} onClick={() => setShown(!isShown)}>{isShown ? text.hide : text.show}</Button>}>
      {isShown && (
        <List>
          <div className="px-4 py-3">
            <input value={filter} aria-label={text.filter} placeholder={text.filter} spellCheck={false} onChange={(e) => setFilter(e.target.value)} className={field} />
          </div>
          {apps.filter((a) => a.name.toLowerCase().includes(wanted)).map((app, i) => (
            // The same app can be installed twice under one ID.
            <Row key={`${app.id} ${i}`} label={app.name}><span className="text-muted">{app.installed === UNKNOWN ? t.dashboard.unknown : app.installed}</span></Row>
          ))}
        </List>
      )}
    </Section>
  );
}

function AppFile({ apps, onImport }: { apps: App[]; onImport: (items: PickItem[], note: string | null) => void }) {
  const { busy, run, setNotice } = useApp();
  const file = useRef<HTMLInputElement>(null);
  const text = t.apps;
  const save = async () => {
    const ids = [...new Set(apps.filter((a) => a.available).map((a) => a.id))];
    const path = await run(() => api.exportApps(ids));
    if (path) setNotice({ kind: "ok", text: text.saved(ids.length, path) });
  };
  const read = async (chosen: File | undefined) => {
    if (!chosen) return;
    const list = await run(async () => api.readApps(await chosen.text()));
    if (!list) return;
    const installed = new Set(apps.map((a) => a.id.toLowerCase()));
    const missing = list.ids.filter((id) => !installed.has(id.toLowerCase()));
    const note = list.other > 0 ? text.otherSource(list.other) : null;
    if (missing.length > 0) onImport(missing.map((id) => ({ id, label: id, checked: true })), note);
    else setNotice({ kind: "ok", text: [text.importNothing, note].filter(Boolean).join(" ") });
  };
  return (
    <Section title={text.list} hint={text.listHint} actions={
      <>
        <Button disabled={busy} onClick={() => file.current?.click()}>{text.import}</Button>
        <Button disabled={busy} onClick={save}>{text.export}</Button>
      </>
    }>
      <input ref={file} type="file" accept=".json" hidden onChange={(e) => {
        void read(e.target.files?.[0]);
        // Allows choosing the same file again.
        e.target.value = "";
      }} />
    </Section>
  );
}
