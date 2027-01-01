import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { count, hostOf, languageName, modeName } from "../lib";
import type { PageProps } from "../main";

export function Overview({ snap, reload }: PageProps) {
  const { settings: s, week } = snap;
  const [draft, setDraft] = useState("");
  useEffect(() => {
    const off = listen("history", () => void reload());
    return () => void off.then((f) => f());
  }, [reload]);

  const online = s.refinement && s.ai.enabled && !snap.aiIsLocal && s.ai.cloudConsent;
  return (
    <>
      <h1 className="flex flex-wrap items-center gap-2">
        {s.activation === "hold" ? "Hold" : "Press"}
        {snap.shortcutLabel.map((k) => <kbd key={k} className="key text-[20px]">{k}</kbd>)}
        and speak
      </h1>
      <p className="mt-2 text-soft">
        {s.activation === "hold" ? "Let go" : "Press it again"} to put the text at your cursor, in any app. Esc cancels.
      </p>

      <textarea value={draft} onChange={(e) => setDraft(e.target.value)} rows={6} aria-label="Practice area"
        placeholder="Click here and try it." className="field mt-7 w-full resize-none p-4 text-[15px] select-text" />

      <dl className="mt-8 grid grid-cols-[8rem_1fr] gap-y-2.5">
        <dt className="text-soft">Language</dt><dd>{languageName(s.language)}</dd>
        <dt className="text-soft">Writing mode</dt>
        <dd>{s.refinement ? `${modeName(s.mode)}${s.contextAware ? ", adjusted to the app you're in" : ""}` : "Off: text is inserted as recognized"}</dd>
        <dt className="text-soft">Privacy</dt>
        <dd>{online ? `Speech stays on this computer. Transcript text is sent to ${hostOf(s.ai.baseUrl)}.` : "Speech and text stay on this computer."}</dd>
        <dt className="text-soft">Last 7 days</dt>
        <dd>{week.dictations ? `${count(week.words, "word")} in ${count(week.dictations, "dictation")}` : "Nothing dictated yet"}</dd>
      </dl>
    </>
  );
}
