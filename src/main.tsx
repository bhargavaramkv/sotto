import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { type Settings, type Snapshot } from "./lib";
import { Dictionary } from "./pages/Dictionary";
import { History } from "./pages/History";
import { Modes } from "./pages/Modes";
import { Overview } from "./pages/Overview";
import { SettingsPage } from "./pages/Settings";
import "./styles.css";

export interface PageProps {
  snap: Snapshot;
  /** Save changed settings. They take effect at once. */
  update: (change: Partial<Settings>) => Promise<void>;
  reload: () => Promise<void>;
  /** Run something, showing its error if it fails. */
  attempt: (work: () => Promise<unknown>) => Promise<boolean>;
}

const PAGES = { Overview, History, Dictionary, "Writing modes": Modes, Settings: SettingsPage };

function App() {
  const [page, setPage] = useState<keyof typeof PAGES>("Overview");
  const [snap, setSnap] = useState<Snapshot | null>(null);
  const [error, setError] = useState("");

  const attempt = useCallback(async (work: () => Promise<unknown>) => {
    try {
      await work();
      setError("");
      return true;
    } catch (e) {
      setError(String(e));
      return false;
    }
  }, []);
  const reload = useCallback(async () => setSnap(await invoke<Snapshot>("snapshot")), []);
  const update = useCallback(async (change: Partial<Settings>) => {
    if (!snap) return;
    const settings = { ...snap.settings, ...change };
    setSnap({ ...snap, settings });
    await attempt(() => invoke("save_settings", { settings }));
    await reload();
  }, [snap, attempt, reload]);

  useEffect(() => void attempt(reload), [attempt, reload]);

  const Page = PAGES[page];
  return (
    <div className="flex h-screen bg-ground">
      <nav className="flex w-44 shrink-0 flex-col gap-0.5 px-3 pt-8" aria-label="Main">
        {(Object.keys(PAGES) as (keyof typeof PAGES)[]).map((p) => (
          <button key={p} onClick={() => setPage(p)} aria-current={p === page ? "page" : undefined}
            className={`rounded-md px-3 py-1.5 text-left ${p === page ? "bg-raised font-medium text-ink" : "text-soft hover:text-ink"}`}>
            {p}
          </button>
        ))}
      </nav>
      <main className="min-w-0 flex-1 overflow-y-auto [scrollbar-gutter:stable]">
        {error && (
          <div role="alert" className="sticky top-0 z-10 flex items-start gap-4 border-b border-live/40 bg-[#33201a] px-8 py-2.5">
            <p className="flex-1 select-text">{error}</p>
            <button className="link" onClick={() => setError("")}>Dismiss</button>
          </div>
        )}
        <div className="mx-auto max-w-[640px] px-8 pt-8 pb-16">
          {snap && <Page snap={snap} update={update} reload={reload} attempt={attempt} />}
        </div>
      </main>
    </div>
  );
}

createRoot(document.getElementById("root")!).render(<App />);
