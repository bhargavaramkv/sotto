import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { type Mode, clock, modeName } from "./lib";
import "./styles.css";

interface View {
  phase: "idle" | "recording" | "finishing" | "refining";
  listening: boolean;
  mode: Mode;
  app: string;
  ai: string | null;
  notice: { text: string; error: boolean } | null;
}

const BARS = 24;

function Waveform() {
  const bars = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const levels = Array<number>(BARS).fill(0);
    const off = listen<number>("level", ({ payload }) => {
      levels.push(payload);
      levels.shift();
      // straight to the DOM: 30 updates a second don't need React
      bars.current?.childNodes.forEach((b, i) => {
        (b as HTMLElement).style.transform = `scaleY(${0.12 + 0.88 * levels[i]})`;
      });
    });
    return () => void off.then((f) => f());
  }, []);
  return (
    <div ref={bars} className="flex h-5 items-center gap-[2px]" aria-hidden>
      {Array.from({ length: BARS }, (_, i) => <i key={i} className="h-full w-[2px] rounded-full bg-live" style={{ transform: "scaleY(.12)" }} />)}
    </div>
  );
}

function Timer() {
  const [start] = useState(Date.now);
  const [now, setNow] = useState(start);
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 250);
    return () => clearInterval(t);
  }, []);
  return <span className="w-9 tabular-nums">{clock(now - start)}</span>;
}

function Overlay() {
  const [view, setView] = useState<View | null>(null);
  const [text, setText] = useState("");
  const [session, setSession] = useState(0);

  useEffect(() => {
    const offs = [
      listen<View>("view", ({ payload }) => {
        setView(payload);
        if (payload.phase === "recording" && !payload.listening) {
          setText("");
          setSession((n) => n + 1);
        }
      }),
      listen<string>("preview", ({ payload }) => setText(payload)),
    ];
    return () => offs.forEach((o) => void o.then((f) => f()));
  }, []);

  if (!view) return null;
  const { phase, notice } = view;
  const recording = phase === "recording";
  const act = (action: string) => () => void invoke("dictation", { action });

  return (
    <div className="flex h-screen flex-col justify-between overflow-hidden rounded-2xl border border-line bg-ground px-4 py-2.5 text-[13px]">
      {notice ? (
        <p role="status" className={`m-auto text-center leading-snug ${notice.error ? "text-ink" : "text-soft"}`}>{notice.text}</p>
      ) : (
        <>
          {/* the newest words stay visible: older lines leave at the top */}
          <div className="flex h-10 flex-col justify-end overflow-hidden leading-5">
            <p className={text ? "" : "text-soft"}>{text || (view.listening ? "Listening…" : "Opening microphone…")}</p>
          </div>
          <div className="flex h-7 items-center gap-3 text-soft">
            {recording ? <><Waveform key={session} /><Timer key={`t${session}`} /></> : (
              <span className="animate-pulse text-live">{phase === "refining" ? "Rewriting…" : "Finishing…"}</span>
            )}
            <span className="min-w-0 flex-1 truncate">
              {modeName(view.mode)}{view.app && ` · ${view.app}`}{view.ai && ` · AI: ${view.ai}`}
            </span>
            <button onClick={act("cancel")} title="Cancel (Esc)" aria-label="Cancel" className="grid size-7 place-items-center rounded-full hover:bg-raised hover:text-ink">
              <svg viewBox="0 0 12 12" className="size-3" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round"><path d="M2 2l8 8M10 2l-8 8" /></svg>
            </button>
            {recording && (
              <button onClick={act("stop")} title="Stop and insert" aria-label="Stop and insert" className="grid size-7 place-items-center rounded-full bg-live text-ground hover:brightness-110">
                <span className="size-2.5 rounded-[2px] bg-current" />
              </button>
            )}
          </div>
        </>
      )}
    </div>
  );
}

createRoot(document.getElementById("root")!).render(<Overlay />);
