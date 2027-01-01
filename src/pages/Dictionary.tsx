import { invoke } from "@tauri-apps/api/core";
import { type FormEvent, useCallback, useEffect, useState } from "react";
import { type Term, splitList } from "../lib";
import type { PageProps } from "../main";

const EMPTY = { id: 0, term: "", heard: "" };

export function Dictionary({ attempt }: PageProps) {
  const [terms, setTerms] = useState<Term[] | null>(null);
  const [form, setForm] = useState(EMPTY);
  const load = useCallback(() => attempt(async () => setTerms(await invoke<Term[]>("terms"))), [attempt]);
  useEffect(() => void load(), [load]);

  const save = async (e: FormEvent) => {
    e.preventDefault();
    const term: Term = { id: form.id, term: form.term, heardAs: splitList(form.heard) };
    if (await attempt(() => invoke("save_term", { term }))) {
      setForm(EMPTY);
      void load();
    }
  };
  const remove = async (id: number) => {
    await attempt(() => invoke("delete_term", { id }));
    if (form.id === id) setForm(EMPTY);
    void load();
  };

  return (
    <>
      <h1>Dictionary</h1>
      <p className="mt-2 text-soft">
        Names and terms you use. Sotto listens for them and always spells them your way. If one keeps coming out wrong, add what it is heard as.
      </p>
      <form onSubmit={save} className="mt-6 flex items-end gap-3">
        <label className="flex-1"><span className="text-[13px] text-soft">Word or phrase</span>
          <input className="field w-full select-text" value={form.term} placeholder="Kubernetes" required onChange={(e) => setForm({ ...form, term: e.target.value })} />
        </label>
        <label className="flex-1"><span className="text-[13px] text-soft">Heard as (optional, separate with commas)</span>
          <input className="field w-full select-text" value={form.heard} placeholder="cooper netties" onChange={(e) => setForm({ ...form, heard: e.target.value })} />
        </label>
        <button className="btn">{form.id ? "Save" : "Add"}</button>
        {!!form.id && <button type="button" className="link pb-1.5" onClick={() => setForm(EMPTY)}>Cancel</button>}
      </form>
      {terms && terms.length > 64 && <p className="mt-4 text-[13px] text-soft">The recognizer can listen for 64 terms at a time and uses the newest. Spelling applies to all of them.</p>}
      <ul className="mt-5 divide-y divide-line">
        {terms?.map((t) => (
          <li key={t.id} className="flex items-baseline gap-4 py-2.5">
            <span className="select-text">{t.term}</span>
            <span className="flex-1 truncate text-[13px] text-soft">{t.heardAs.length > 0 && `heard as ${t.heardAs.join(", ")}`}</span>
            <button className="link" aria-label={`Edit ${t.term}`} onClick={() => setForm({ id: t.id, term: t.term, heard: t.heardAs.join(", ") })}>Edit</button>
            <button className="link" aria-label={`Delete ${t.term}`} onClick={() => remove(t.id)}>Delete</button>
          </li>
        ))}
      </ul>
    </>
  );
}
