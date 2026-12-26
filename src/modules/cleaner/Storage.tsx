import { useEffect, useState } from "react";
import { File, Folder } from "lucide-react";
import { Bar, Button, List, Section } from "../../components/ui";
import type { Drive } from "../../lib/bindings/Drive";
import type { FolderView } from "../../lib/bindings/FolderView";
import type { SizedEntry } from "../../lib/bindings/SizedEntry";
import { formatBytes } from "../../lib/format";
import { api, errorText } from "../../lib/ipc";
import { useApp } from "../../stores/app";
import { t } from "../../strings/en";

/** Shows sizes only. Runs beside other actions, because a whole drive takes a while. */
export function Storage() {
  const setNotice = useApp((s) => s.setNotice);
  const [drives, setDrives] = useState<Drive[]>([]);
  const [view, setView] = useState<FolderView | null>(null);
  const [measuring, setMeasuring] = useState<string | null>(null);
  const text = t.storage;

  useEffect(() => {
    api.drives().then(setDrives, (e: unknown) => setNotice({ kind: "error", text: errorText(e) }));
    return () => void api.cancelAnalysis();
  }, [setNotice]);

  const open = async (path: string) => {
    setMeasuring(path);
    try {
      const result = await api.analyzeFolder(path);
      // Nothing comes back if a newer scan replaced this one.
      if (!result) return;
      setView(result);
    } catch (e) {
      setNotice({ kind: "error", text: errorText(e) });
    }
    setMeasuring(null);
  };
  const cancel = () => {
    void api.cancelAnalysis();
    setMeasuring(null);
  };
  const show = (path: string) => void api.showInExplorer(path).catch((e: unknown) => setNotice({ kind: "error", text: errorText(e) }));

  return (
    <Section title={text.title} hint={text.hint}>
      <List>
        {drives.map((drive) => (
          <div key={drive.path} className="flex items-center gap-4 px-4 py-2.5">
            <span className="w-8 font-medium">{drive.path}</span>
            <Bar share={1 - drive.free / drive.total} />
            <span className="w-44 text-right tabular-nums">{text.free(formatBytes(drive.free), formatBytes(drive.total))}</span>
            <Button disabled={measuring !== null} onClick={() => open(drive.path)}>{text.analyze}</Button>
          </div>
        ))}
      </List>
      <div role="status">
        {measuring && (
          <p className="mt-3 flex items-center gap-3 text-muted">{text.measuring(measuring)} <Button onClick={cancel}>{t.common.cancel}</Button></p>
        )}
      </div>
      {view && !measuring && (
        <div className="mt-4">
          <div className="mb-2 flex items-center justify-between gap-4">
            <p className="min-w-0"><span className="font-mono text-xs break-all">{view.path}</span><br /><span className="text-muted">{text.total(formatBytes(view.total))}</span></p>
            {view.parent && <Button onClick={() => view.parent && open(view.parent)}>{text.up}</Button>}
          </div>
          {view.entries.length === 0 ? <p className="text-muted">{text.empty}</p> : (
            <List>{view.entries.map((e) => <Entry key={e.path} entry={e} total={view.total} onOpen={open} onShow={show} />)}</List>
          )}
          {(view.hidden > 0 || view.unreadable > 0) && (
            <p className="mt-2 text-[13px] text-muted">{[view.hidden > 0 && text.more(view.hidden), view.unreadable > 0 && text.unreadable(view.unreadable)].filter(Boolean).join(" ")}</p>
          )}
          {view.files.length > 0 && (
            <>
              <h3 className="mt-5 mb-2 font-semibold">{text.files}</h3>
              <List>{view.files.map((e) => <Entry key={e.path} entry={e} total={view.total} onOpen={open} onShow={show} full />)}</List>
            </>
          )}
        </div>
      )}
    </Section>
  );
}

function Entry({ entry, total, full, onOpen, onShow }: {
  entry: SizedEntry; total: number; full?: boolean; onOpen: (path: string) => void; onShow: (path: string) => void;
}) {
  const text = t.storage;
  const Icon = entry.isFolder ? Folder : File;
  return (
    <div className="flex items-center gap-3 px-4 py-1.5">
      <Icon size={16} className="shrink-0 text-muted" />
      <span className="min-w-0 flex-1" title={entry.path}>
        {entry.isFolder
          ? <button type="button" aria-label={text.openOf(entry.name)} onClick={() => onOpen(entry.path)} className="block max-w-full truncate rounded text-left hover:underline">{entry.name}</button>
          : <span className="block truncate">{entry.name}</span>}
        {full && <span className="block truncate text-xs text-muted">{entry.path}</span>}
      </span>
      {!full && <span className="flex w-28"><Bar share={total > 0 ? entry.bytes / total : 0} /></span>}
      <span className="w-20 text-right tabular-nums">{formatBytes(entry.bytes)}</span>
      <Button variant="quiet" aria-label={text.showOf(entry.name)} onClick={() => onShow(entry.path)}>{text.show}</Button>
    </div>
  );
}
