import { useEffect } from "react";
import { X } from "lucide-react";
import type { ChangeSet } from "../lib/bindings/ChangeSet";
import { api } from "../lib/ipc";
import { formatTime } from "../lib/format";
import { useApp } from "../stores/app";
import { t } from "../strings/en";
import { Button } from "../components/ui";
import { Cleaner } from "../modules/cleaner/Cleaner";
import { Dashboard } from "../modules/dashboard/Dashboard";
import { Debloat } from "../modules/debloat/Debloat";
import { Gaming } from "../modules/gaming/Gaming";
import { Hardware } from "../modules/hardware/Hardware";
import { NetworkPage } from "../modules/network/NetworkPage";
import { Power } from "../modules/power/Power";
import { Privacy } from "../modules/privacy/Privacy";
import { Rescue } from "../modules/rescue/Rescue";
import { SettingsPage } from "../modules/settings/SettingsPage";
import { Startup } from "../modules/startup/Startup";
import { Apps } from "../modules/winget/Apps";
import { Sidebar } from "./Sidebar";
import { useTheme } from "./useTheme";

export function App() {
  const { page, load } = useApp();
  useTheme();
  useEffect(() => void load(), [load]);

  return (
    <div className="grid h-full grid-cols-[232px_1fr]">
      <Sidebar />
      <main key={page} className="overflow-y-auto px-8 py-7">
        <div className="mx-auto max-w-3xl">
          <Interrupted />
          <NoticeBar />
          <Page />
        </div>
      </main>
    </div>
  );
}

function Page() {
  const page = useApp((s) => s.page);
  switch (page) {
    case "dashboard": return <Dashboard />;
    case "debloat": return <Debloat />;
    case "gaming": return <Gaming />;
    case "network": return <NetworkPage />;
    case "privacy": return <Privacy />;
    case "cleaner": return <Cleaner />;
    case "startup": return <Startup />;
    case "power": return <Power />;
    case "rescue": return <Rescue />;
    case "settings": return <SettingsPage />;
    case "winget": return <Apps />;
    case "hardware": return <Hardware />;
  }
}

function NoticeBar() {
  const { notice, setNotice } = useApp();
  // The live region has to exist before its text does, or it is not announced.
  return (
    <div role="status">
      {notice && (
        <div className={`mb-5 flex items-start justify-between gap-4 rounded-lg border bg-panel py-2 pr-2 pl-4 ${notice.kind === "ok" ? "border-ok" : "border-danger"}`}>
          <p className="py-1 select-text">{notice.text}</p>
          <button type="button" aria-label={t.common.dismiss} onClick={() => setNotice(null)} className="rounded p-1.5 hover:bg-hover">
            <X size={16} />
          </button>
        </div>
      )}
    </div>
  );
}

function Interrupted() {
  const { history, run, busy } = useApp();
  const pending = history?.changes.filter((c) => c.status === "pending") ?? [];
  // While an action runs, its own record is pending too.
  if (busy) return null;
  const act = (change: ChangeSet, undo: boolean) =>
    run(() => (undo ? api.rollback(change.scope, change.id, null, false) : api.keepInterrupted(change.scope, change.id)));
  return pending.map((change) => (
    <div key={change.id} className="mb-5 flex flex-wrap items-center justify-between gap-4 rounded-lg border border-warn bg-panel px-4 py-3">
      <div className="max-w-[48ch]">
        <p className="font-semibold">{t.interrupted.title}</p>
        <p className="text-muted">{formatTime(change.createdAt)}. {t.interrupted.body}</p>
      </div>
      <div className="flex gap-2">
        <Button onClick={() => act(change, false)}>{t.interrupted.keep}</Button>
        <Button variant="primary" onClick={() => act(change, true)}>{t.interrupted.undo}</Button>
      </div>
    </div>
  ));
}
