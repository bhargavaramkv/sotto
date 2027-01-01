import type { ReactNode } from "react";
import { MODES, type Mode } from "./lib";

export function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="mt-9 first-of-type:mt-7">
      <h2 className="mb-1">{title}</h2>
      <div className="divide-y divide-line">{children}</div>
    </section>
  );
}

export function Row({ label, hint, children }: { label: string; hint?: ReactNode; children: ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-6 py-3">
      <div className="min-w-0">
        <div>{label}</div>
        {hint && <div className="text-[13px] leading-snug text-soft">{hint}</div>}
      </div>
      <div className="shrink-0">{children}</div>
    </div>
  );
}

export function Switch({ label, on, set, disabled }: { label: string; on: boolean; set: (on: boolean) => void; disabled?: boolean }) {
  return (
    <button role="switch" aria-checked={on} aria-label={label} disabled={disabled} onClick={() => set(!on)}
      className={`relative h-5 w-9 rounded-full transition-colors disabled:opacity-40 ${on ? "bg-live" : "bg-line"}`}>
      <span className={`absolute top-0.5 left-0.5 size-4 rounded-full bg-ink transition-transform ${on ? "translate-x-4" : ""}`} />
    </button>
  );
}

export function Select<T extends string>({ label, value, set, options }: { label: string; value: T; set: (v: T) => void; options: [T, string][] }) {
  return (
    <select aria-label={label} className="field max-w-64" value={value} onChange={(e) => set(e.target.value as T)}>
      {options.map(([v, name]) => <option key={v} value={v}>{name}</option>)}
    </select>
  );
}

export const MODE_OPTIONS = MODES.map((m): [Mode, string] => [m.id, m.name]);
