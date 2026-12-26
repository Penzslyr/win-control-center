import { ShieldAlert } from "lucide-react";
import { useApp } from "../stores/app";
import { t } from "../strings/en";
import { alwaysVisible, groups, modules, type ModuleInfo } from "./modules";

export function Sidebar() {
  const { settings, helperOn, busy } = useApp();
  const hidden = settings?.hiddenModules ?? [];
  const visible = modules.filter((m) => alwaysVisible.includes(m.id) || !hidden.includes(m.id));
  const top = visible.filter((m) => m.id === "dashboard");
  const bottom = visible.filter((m) => m.id === "settings");

  return (
    <nav aria-label={t.app.name} className="flex flex-col overflow-y-auto border-r border-line bg-panel px-3 py-5">
      <p className="mb-5 px-3 font-display text-[15px] font-semibold">{t.app.name}</p>
      <Items items={top} />
      {groups.map((group) => {
        const items = visible.filter((m) => m.group === group);
        return items.length > 0 && (
          <div key={group} className="mt-5">
            <h2 className="mb-1 px-3 text-[13px] text-muted">{t.groups[group]}</h2>
            <Items items={items} />
          </div>
        );
      })}
      <div className="mt-auto pt-5">
        {helperOn && !busy && (
          <p className="mb-2 flex items-center gap-2 px-3 text-[13px] text-muted">
            <ShieldAlert size={15} className="shrink-0" />
            {t.common.helperOn}
          </p>
        )}
        <Items items={bottom} />
      </div>
    </nav>
  );
}

function Items({ items }: { items: ModuleInfo[] }) {
  const { page, go } = useApp();
  return (
    <ul>
      {items.map(({ id, icon: Icon }) => (
        <li key={id}>
          <button
            type="button"
            aria-current={page === id ? "page" : undefined}
            onClick={() => go(id)}
            className="flex w-full items-center gap-3 rounded-md px-3 py-1.5 text-left hover:bg-hover aria-[current=page]:bg-hover aria-[current=page]:font-semibold"
          >
            <Icon size={17} strokeWidth={1.75} className={`shrink-0 ${page === id ? "text-accent" : ""}`} />
            {t.modules[id].name}
          </button>
        </li>
      ))}
    </ul>
  );
}
