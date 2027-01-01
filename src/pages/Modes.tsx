import { type FormEvent, useState } from "react";
import { KINDS, MODES, type Mode } from "../lib";
import type { PageProps } from "../main";
import { MODE_OPTIONS, Row, Section, Select, Switch } from "../ui";

export function Modes({ snap, update }: PageProps) {
  const s = snap.settings;
  const [exe, setExe] = useState("");
  const aiOn = s.refinement && s.ai.enabled;

  const addRule = (e: FormEvent) => {
    e.preventDefault();
    const name = exe.trim().toLowerCase();
    const file = name.endsWith(".exe") ? name : `${name}.exe`;
    void update({ appRules: [...s.appRules.filter((r) => r.exe !== file), { exe: file, mode: s.mode }] });
    setExe("");
  };

  return (
    <>
      <h1>Writing modes</h1>
      <p className="mt-2 text-soft">How much Sotto tidies what you said{s.contextAware && " where no app setting below applies"}.</p>
      <div role="radiogroup" aria-label="Default writing mode" className={`mt-5 divide-y divide-line ${s.refinement ? "" : "pointer-events-none opacity-40"}`}>
        {MODES.map((m) => (
          <label key={m.id} className="flex cursor-pointer gap-3.5 py-3">
            <input type="radio" name="mode" className="mt-1 size-4 accent-live" checked={s.mode === m.id} disabled={!s.refinement} onChange={() => update({ mode: m.id })} />
            <span>
              <span className={s.mode === m.id ? "font-medium" : ""}>{m.name}</span>
              <span className="text-soft"> — {m.about}{m.ai && !aiOn && " Needs AI rewriting; without it, works like Clean."}</span>
              <span className="block text-[13px] text-soft italic">“{m.example}”</span>
            </span>
          </label>
        ))}
      </div>
      <Section title="By app">
        <Row label="Choose the mode from the app in use" hint="Looks at the app's name, and the tab title in browsers. Neither is stored beyond the app name in History.">
          <Switch label="Choose the mode from the app in use" on={s.contextAware} set={(contextAware) => update({ contextAware })} />
        </Row>
        {s.contextAware && KINDS.map((k) => (
          <Row key={k.id} label={k.name} hint={k.about}>
            <Select label={`Mode for ${k.name}`} value={s.kindModes[k.id] ?? ("" as Mode)} options={[["" as Mode, "Default"], ...MODE_OPTIONS]}
              set={(m) => { const kindModes = { ...s.kindModes, [k.id]: m }; if (!m) delete kindModes[k.id]; void update({ kindModes }); }} />
          </Row>
        ))}
        {s.contextAware && s.appRules.map((r) => (
          <Row key={r.exe} label={r.exe}>
            <span className="flex items-center gap-4">
              <Select label={`Mode for ${r.exe}`} value={r.mode} options={MODE_OPTIONS}
                set={(mode) => update({ appRules: s.appRules.map((x) => (x.exe === r.exe ? { ...x, mode } : x)) })} />
              <button className="link" onClick={() => update({ appRules: s.appRules.filter((x) => x.exe !== r.exe) })}>Remove</button>
            </span>
          </Row>
        ))}
        {s.contextAware && (
          <form onSubmit={addRule}>
            <Row label="Another app" hint="Its file name, such as notion.exe. This overrides the groups above.">
              <span className="flex gap-3">
                <input className="field w-40 select-text" value={exe} required aria-label="App file name" placeholder="notion.exe" onChange={(e) => setExe(e.target.value)} />
                <button className="btn">Add</button>
              </span>
            </Row>
          </form>
        )}
      </Section>
    </>
  );
}
