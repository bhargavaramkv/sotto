import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import { type Entry, dayLabel, modeName } from "../lib";
import type { PageProps } from "../main";

const PAGE = 50;

function Item({ e, attempt, changed }: { e: Entry; attempt: PageProps["attempt"]; changed: () => void }) {
  const [editing, setEditing] = useState<string | null>(null);
  const [spoken, setSpoken] = useState(false);
  const [copied, setCopied] = useState(false);

  const copy = async () => {
    if (await attempt(() => invoke("copy_text", { text: editing ?? e.text }))) {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    }
  };
  const save = async () => {
    if (await attempt(() => invoke("edit_entry", { id: e.id, text: editing }))) {
      setEditing(null);
      changed();
    }
  };
  const remove = async () => (await attempt(() => invoke("delete_entry", { id: e.id }))) && changed();

  return (
    <li className="group py-3.5">
      {editing === null
        ? <p className="whitespace-pre-wrap select-text">{spoken ? e.raw : e.text}</p>
        : <textarea autoFocus className="field w-full select-text" rows={Math.min(12, 2 + Math.ceil(editing.length / 80))} value={editing}
            aria-label="Edit text" onChange={(x) => setEditing(x.target.value)} />}
      <div className="mt-1 flex gap-4 text-[13px] text-soft">
        <span className="flex-1 truncate">
          {[new Date(e.createdAt).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" }), e.app, modeName(e.mode), e.aiModel && `AI: ${e.aiModel}`].filter(Boolean).join(" · ")}
        </span>
        {editing === null ? (
          <span className={`flex gap-4 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100 ${copied ? "" : "opacity-0"}`}>
            {e.raw !== e.text && <button className="link" aria-pressed={spoken} onClick={() => setSpoken(!spoken)}>{spoken ? "As inserted" : "As spoken"}</button>}
            <button className="link" onClick={copy}>{copied ? "Copied" : "Copy"}</button>
            <button className="link" onClick={() => setEditing(e.text)}>Edit</button>
            <button className="link" onClick={remove}>Delete</button>
          </span>
        ) : (
          <span className="flex gap-4">
            <button className="link" onClick={() => setEditing(null)}>Cancel</button>
            <button className="link text-ink" onClick={save}>Save</button>
          </span>
        )}
      </div>
    </li>
  );
}

export function History({ snap, attempt }: PageProps) {
  const [query, setQuery] = useState("");
  const [entries, setEntries] = useState<Entry[] | null>(null);
  const [limit, setLimit] = useState(PAGE);
  const [sure, setSure] = useState(false);
  const latest = useRef(0);

  const load = useCallback(() => attempt(async () => {
    const n = ++latest.current;
    const found = await invoke<Entry[]>("history", { query, limit, offset: 0 });
    if (n === latest.current) setEntries(found); // a slower, older search must not win
  }), [attempt, query, limit]);

  useEffect(() => {
    void load();
    const off = listen("history", () => void load());
    return () => void off.then((f) => f());
  }, [load]);

  const days = Object.entries(Object.groupBy(entries ?? [], (e) => dayLabel(e.createdAt)));
  return (
    <>
      <div className="flex items-baseline justify-between">
        <h1>History</h1>
        {sure ? (
          <span className="flex gap-4">
            <span className="text-soft">Delete everything?</span>
            <button className="link" onClick={() => setSure(false)}>Keep</button>
            <button className="link text-live" onClick={async () => { await attempt(() => invoke("clear_history")); setSure(false); void load(); }}>Delete all</button>
          </span>
        ) : !!entries?.length && <button className="link" onClick={() => setSure(true)}>Clear history</button>}
      </div>
      <input type="search" className="field mt-5 w-full select-text" placeholder="Search text or app" aria-label="Search history"
        value={query} onChange={(e) => { setQuery(e.target.value); setLimit(PAGE); }} />
      {entries?.length === 0 && (
        <p className="mt-8 text-soft">
          {query ? `Nothing matches “${query}”.` : snap.settings.history ? "Your dictations will appear here. They are kept only on this computer." : "History is off. Turn it on in Settings."}
        </p>
      )}
      {days.map(([day, items]) => (
        <section key={day} className="mt-7">
          <h2 className="text-soft">{day}</h2>
          <ul className="divide-y divide-line">{items!.map((e) => <Item key={e.id} e={e} attempt={attempt} changed={load} />)}</ul>
        </section>
      ))}
      {entries?.length === limit && <button className="btn mt-4" onClick={() => setLimit(limit + PAGE)}>Show more</button>}
    </>
  );
}
