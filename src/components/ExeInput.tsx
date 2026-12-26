import { useId, useState } from "react";
import type { RunningApp } from "../lib/bindings/RunningApp";
import { api } from "../lib/ipc";
import { t } from "../strings/en";

/** File name of a program, or the reason why the text cannot be used. */
export function parseExe(text: string, existing: string[]): { exe: string } | { error: string } {
  // A pasted path is fine; only its file name matters.
  const exe = text.trim().replace(/^"|"$/g, "").split(/[\\/]/).pop() ?? "";
  if (!/^[^<>:"|?*]+\.exe$/i.test(exe)) return { error: t.exe.invalid };
  if (existing.some((e) => e.toLowerCase() === exe.toLowerCase())) return { error: t.exe.duplicate };
  return { exe };
}

/** Text field for a program, with the open programs as suggestions. */
export function ExeInput({ value, error, errorId, onChange }: { value: string; error: string; errorId: string; onChange: (value: string) => void }) {
  const [apps, setApps] = useState<RunningApp[]>([]);
  const id = useId();
  return (
    <label className="min-w-44 flex-1">
      <span className="mb-1 block text-[13px] text-muted">{t.exe.label}</span>
      <input list={id} value={value} placeholder={t.exe.placeholder} spellCheck={false} aria-invalid={error !== ""} aria-describedby={errorId}
        onFocus={() => void api.runningApps().then(setApps, () => setApps([]))} onChange={(e) => onChange(e.target.value)}
        className="min-h-8 w-full rounded-md border border-line bg-panel px-2 placeholder:text-muted" />
      <datalist id={id}>{apps.map((a) => <option key={a.exe} value={a.exe}>{a.title}</option>)}</datalist>
    </label>
  );
}
