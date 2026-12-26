import { useEffect, useId, useRef, useState, type ButtonHTMLAttributes, type ReactNode, type SelectHTMLAttributes } from "react";
import { X } from "lucide-react";
import type { ChangeStatus } from "../lib/bindings/ChangeStatus";
import type { OpStatus } from "../lib/bindings/OpStatus";
import type { Risk } from "../lib/bindings/Risk";
import { t } from "../strings/en";

type Variant = "primary" | "normal" | "danger" | "quiet";

const variants: Record<Variant, string> = {
  primary: "bg-accent text-on-accent enabled:hover:brightness-110",
  normal: "border border-line bg-panel enabled:hover:bg-hover",
  danger: "border border-danger text-danger enabled:hover:bg-danger enabled:hover:text-panel",
  quiet: "text-accent enabled:hover:bg-hover",
};

export function Button({ variant = "normal", className = "", ...props }: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: Variant }) {
  return (
    <button
      type="button"
      className={`inline-flex min-h-8 items-center justify-center gap-2 rounded-md px-3 py-1 font-medium whitespace-nowrap disabled:opacity-50 ${variants[variant]} ${className}`}
      {...props}
    />
  );
}

export function Select({ className = "", ...props }: SelectHTMLAttributes<HTMLSelectElement>) {
  return <select className={`min-h-8 rounded-md border border-line bg-panel px-2 disabled:opacity-50 ${className}`} {...props} />;
}

export function RemoveButton({ label, onClick }: { label: string; onClick: () => void }) {
  return <button type="button" aria-label={label} title={label} onClick={onClick} className="rounded p-1.5 hover:bg-hover"><X size={16} /></button>;
}

export function PageHeader({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <header className="mb-6">
      <h1 className="text-2xl font-semibold">{title}</h1>
      {children && <p className="mt-1 max-w-[65ch] text-muted">{children}</p>}
    </header>
  );
}

export function Section({ title, hint, actions, children }: { title: string; hint?: string; actions?: ReactNode; children: ReactNode }) {
  return (
    <section className="mb-8">
      <div className="mb-2 flex flex-wrap items-end justify-between gap-x-6 gap-y-2">
        <div className="min-w-0">
          <h2 className="text-base font-semibold">{title}</h2>
          {hint && <p className="max-w-[65ch] text-muted">{hint}</p>}
        </div>
        {actions && <div className="flex gap-2">{actions}</div>}
      </div>
      {children}
    </section>
  );
}

/** A bordered list; its rows are separated by lines. */
export function List({ children }: { children: ReactNode }) {
  return <div className="divide-y divide-line rounded-lg border border-line bg-panel">{children}</div>;
}

export function Row({ label, hint, children }: { label: ReactNode; hint?: ReactNode; children?: ReactNode }) {
  return (
    <div className="flex min-h-12 items-center justify-between gap-6 px-4 py-2.5">
      <div className="min-w-0">
        <div>{label}</div>
        {hint && <div className="text-[13px] text-muted">{hint}</div>}
      </div>
      <div className="flex shrink-0 items-center gap-3 text-right tabular-nums">{children}</div>
    </div>
  );
}

export function Toggle({ label, hint, checked, disabled, onChange }: { label: ReactNode; hint?: ReactNode; checked: boolean; disabled?: boolean; onChange: (checked: boolean) => void }) {
  const id = useId();
  return (
    <Row label={<label htmlFor={id}>{label}</label>} hint={hint}>
      <input
        id={id}
        type="checkbox"
        role="switch"
        checked={checked}
        disabled={disabled}
        onChange={(e) => onChange(e.target.checked)}
        className="relative h-5 w-10 appearance-none disabled:opacity-50 rounded-full border border-muted bg-transparent transition-colors before:absolute before:top-[3px] before:left-[3px] before:size-3 before:rounded-full before:bg-muted before:transition-transform checked:border-accent checked:bg-accent checked:before:translate-x-5 checked:before:bg-on-accent motion-reduce:transition-none motion-reduce:before:transition-none"
      />
    </Row>
  );
}

export function Bar({ share }: { share: number }) {
  return (
    <span aria-hidden className="h-2 min-w-16 flex-1 overflow-hidden rounded-full bg-hover">
      <span className="block h-full rounded-full bg-accent" style={{ width: `${Math.max(0, Math.min(1, share)) * 100}%` }} />
    </span>
  );
}

const riskColor: Record<Risk, string> = { SAFE: "text-ok", CAUTION: "text-warn", EXPERT: "text-danger" };

export function RiskBadge({ risk }: { risk: Risk }) {
  return <span className={`rounded border border-current px-1.5 text-xs font-medium ${riskColor[risk]}`}>{t.risk[risk]}</span>;
}

const statusColor: Record<ChangeStatus | OpStatus, string> = {
  pending: "text-warn", applied: "text-accent", unchanged: "text-muted", partial: "text-warn",
  failed: "text-danger", reverted: "text-muted", conflict: "text-warn",
};

export function StatusText({ status }: { status: ChangeStatus | OpStatus }) {
  return <span className={`font-medium ${statusColor[status]}`}>{t.history.status[status]}</span>;
}

export function Checkbox({ label, checked, disabled, onChange }: { label: string; checked: boolean; disabled?: boolean; onChange: (checked: boolean) => void }) {
  return (
    <input type="checkbox" aria-label={label} checked={checked} disabled={disabled} onChange={(e) => onChange(e.target.checked)}
      className="size-4 shrink-0 accent-accent disabled:opacity-50" />
  );
}

export interface PickItem {
  id: string;
  label: string;
  hint?: string;
  checked: boolean;
}

/** Lets the user review a list and untick what they do not want. */
export function PickDialog({ title, body, items, confirm, onConfirm, onCancel }: {
  title: string; body: string; items: PickItem[]; confirm: (count: number) => string;
  onConfirm: (ids: string[]) => void; onCancel: () => void;
}) {
  const [picked, setPicked] = useState(() => new Set(items.filter((i) => i.checked).map((i) => i.id)));
  const toggle = (id: string, on: boolean) => {
    const next = new Set(picked);
    if (on) next.add(id);
    else next.delete(id);
    setPicked(next);
  };
  return (
    <ConfirmDialog title={title} body={body} confirm={confirm(picked.size)} disabled={picked.size === 0}
      onConfirm={() => onConfirm([...picked])} onCancel={onCancel}>
      <ul className="mt-4 max-h-[50vh] overflow-y-auto rounded-md border border-line">
        {items.map((item) => (
          <li key={item.id} className="border-b border-line last:border-0">
            <label className="flex items-start gap-3 px-3 py-2">
              <span className="pt-0.5"><Checkbox label={item.label} checked={picked.has(item.id)} onChange={(on) => toggle(item.id, on)} /></span>
              <span>
                <span className="block">{item.label}</span>
                {item.hint && <span className="block text-[13px] text-muted">{item.hint}</span>}
              </span>
            </label>
          </li>
        ))}
      </ul>
    </ConfirmDialog>
  );
}

/** Modal question. Closing it in any other way counts as cancelling. */
export function ConfirmDialog(props: {
  title: string;
  body: string;
  items?: string[];
  confirm: string;
  cancel?: string;
  danger?: boolean;
  disabled?: boolean;
  children?: ReactNode;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => ref.current?.showModal(), []);
  return (
    <dialog
      ref={ref}
      aria-label={props.title}
      onCancel={(e) => {
        e.preventDefault();
        props.onCancel();
      }}
      className="m-auto w-[min(30rem,calc(100vw-3rem))] rounded-xl border border-line bg-panel p-6 text-ink shadow-2xl"
    >
      <h2 className="text-lg font-semibold">{props.title}</h2>
      <p className="mt-2 text-muted">{props.body}</p>
      {props.items && (
        <ul className="mt-4 max-h-48 overflow-y-auto rounded-md border border-line">
          {props.items.map((item, i) => (
            <li key={i} className="border-b border-line px-3 py-1.5 last:border-0">{item}</li>
          ))}
        </ul>
      )}
      {props.children}
      <div className="mt-6 flex justify-end gap-2">
        <Button onClick={props.onCancel}>{props.cancel ?? t.common.cancel}</Button>
        <Button variant={props.danger ? "danger" : "primary"} disabled={props.disabled} onClick={props.onConfirm}>{props.confirm}</Button>
      </div>
    </dialog>
  );
}
