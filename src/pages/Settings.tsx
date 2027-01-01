import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { PROVIDERS, type Provider, type Settings, hostOf, languageName } from "../lib";
import type { PageProps } from "../main";
import { Row, Section, Select, Switch } from "../ui";

function Shortcut({ snap, update }: PageProps) {
  const [choosing, setChoosing] = useState(false);
  const [problem, setProblem] = useState("");
  useEffect(() => {
    if (!choosing) return;
    const stop = () => setChoosing(false);
    void invoke("choose_shortcut", { on: true });
    window.addEventListener("blur", stop);
    const off = listen<{ keys: number[]; label: string[]; usable: boolean } | null>("shortcut", ({ payload }) => {
      setChoosing(false);
      if (payload && !payload.usable) setProblem(`${payload.label.join(" + ")} would get in the way of typing. Use two modifier keys, a modifier and a key, or a function key.`);
      else if (payload) void update({ shortcut: payload.keys });
    });
    return () => {
      window.removeEventListener("blur", stop);
      void off.then((f) => f());
      void invoke("choose_shortcut", { on: false });
    };
    // restarting this while keys are held would lose them, so it doesn't follow `update`
  }, [choosing]);
  return (
    <Row label="Shortcut" hint={problem || (choosing ? "Press the keys together, then let go. Esc keeps the old one." : "Works in every app")}>
      <button className={`btn ${choosing ? "border-live" : ""}`} onClick={() => { setProblem(""); setChoosing(true); }}>
        {choosing ? "Press keys…" : snap.shortcutLabel.join(" + ")}
      </button>
    </Row>
  );
}

function Languages({ snap, update, reload, attempt }: PageProps) {
  const [wanted, setWanted] = useState("");
  const [done, setDone] = useState<number | null>(null);
  useEffect(() => {
    const off = listen<{ done: number }>("download", ({ payload }) => setDone(payload.done));
    return () => void off.then((f) => f());
  }, []);
  const options = (installed: boolean) => snap.languages.filter((p) => p.installed === installed).flatMap((p) => p.languages)
    .map((l): [string, string] => [l, languageName(l)]).sort((a, b) => a[1].localeCompare(b[1]));
  const missing = options(false);
  const choice = wanted || missing[0]?.[0];
  const pack = snap.languages.find((p) => p.languages.includes(choice));
  const extra = snap.languages.filter((p) => p.installed && !p.languages.includes(snap.settings.language));

  const download = async () => {
    setDone(0);
    const ok = await attempt(() => invoke("download_language", { language: choice }));
    setDone(null);
    setWanted("");
    if (ok) await update({ language: choice });
  };
  return (
    <Section title="Language">
      <Row label="I speak"><Select label="Spoken language" value={snap.settings.language} options={options(true)} set={(language) => update({ language })} /></Row>
      {pack && (
        <Row label="Add a language" hint={`Downloads ${Math.round(pack.size / 1048576)} MB once from Hugging Face, for ${pack.languages.map(languageName).join(", ")}.`}>
          <span className="flex gap-3">
            <Select label="Language to add" value={choice} options={missing} set={setWanted} />
            <button className="btn w-28" disabled={done !== null} onClick={download}>{done === null ? "Download" : `${Math.round(done * 100)}%`}</button>
          </span>
        </Row>
      )}
      {extra.map((p) => (
        <Row key={p.file} label={p.languages.map(languageName).join(", ")} hint="Downloaded, not in use">
          <button className="link" onClick={async () => { await attempt(() => invoke("remove_language", { file: p.file })); await reload(); }}>Remove</button>
        </Row>
      ))}
    </Section>
  );
}

function Ai({ snap, update, reload, attempt }: PageProps) {
  const ai = snap.settings.ai;
  const preset = PROVIDERS[ai.provider];
  const [url, setUrl] = useState(ai.baseUrl);
  const [model, setModel] = useState(ai.model);
  const [key, setKey] = useState("");
  const [test, setTest] = useState("");
  useEffect(() => { setUrl(ai.baseUrl); setModel(ai.model); }, [ai.baseUrl, ai.model]);

  const set = (change: Partial<Settings["ai"]>) => { setTest(""); return update({ ai: { ...ai, ...change } }); };
  // agreeing to one service isn't agreeing to another
  const setAddress = (baseUrl: string) => baseUrl !== ai.baseUrl && set({ baseUrl, cloudConsent: false });
  const saveKey = async () => {
    await attempt(() => invoke("set_api_key", { provider: ai.provider, key }));
    setKey("");
    await reload();
  };
  const runTest = async () => {
    setTest("Testing…");
    const ok = await attempt(async () => { await invoke("test_ai"); });
    setTest(ok ? "It works." : "");
  };

  return (
    <Section title="AI rewriting">
      <Row label="Rewrite text with a language model" hint="Optional. It gets the finished transcript and your dictionary terms, never audio. Verbatim text is never sent.">
        <Switch label="Rewrite text with a language model" on={ai.enabled} disabled={!snap.settings.refinement} set={(enabled) => set({ enabled })} />
      </Row>
      {ai.enabled && snap.settings.refinement && <>
        <Row label="Service">
          <Select label="AI service" value={ai.provider} options={Object.entries(PROVIDERS).map(([id, p]) => [id as Provider, p.name])}
            set={(provider) => set({ provider, baseUrl: PROVIDERS[provider].baseUrl, model: PROVIDERS[provider].model, cloudConsent: false })} />
        </Row>
        <Row label="Address">
          <input className="field w-64 select-text" aria-label="Service address" value={url} onChange={(e) => setUrl(e.target.value)} onBlur={() => setAddress(url.trim())} />
        </Row>
        <Row label="Model" hint={ai.provider === "ollama" ? "A model you have pulled, by name" : ai.provider === "anthropic" ? "Smaller models answer faster" : undefined}>
          <input className="field w-64 select-text" aria-label="Model" list="models" value={model} onChange={(e) => setModel(e.target.value)} onBlur={() => model !== ai.model && set({ model: model.trim() })} />
          <datalist id="models">{preset.models.map((m) => <option key={m} value={m} />)}</datalist>
        </Row>
        {preset.key && (
          <Row label="API key" hint={snap.hasKey ? "Saved in Windows Credential Manager" : "Will be kept in Windows Credential Manager"}>
            <span className="flex gap-3">
              <input type="password" autoComplete="off" className="field w-44 select-text" aria-label="API key" value={key} placeholder={snap.hasKey ? "Replace key" : "Paste key"} onChange={(e) => setKey(e.target.value)} />
              {key || !snap.hasKey ? <button className="btn" disabled={!key} onClick={saveKey}>Save</button> : <button className="btn" onClick={saveKey}>Remove</button>}
            </span>
          </Row>
        )}
        {!snap.aiIsLocal && (
          <Row label={`Allow sending my transcripts to ${hostOf(ai.baseUrl)}`} hint="This service is not on this computer. Until you allow it, nothing is sent and text is only tidied locally.">
            <Switch label="Allow sending transcripts" on={ai.cloudConsent} set={(cloudConsent) => set({ cloudConsent })} />
          </Row>
        )}
        <Row label="Connection" hint={test || "Sends one made-up sentence"}>
          <button className="btn" disabled={test === "Testing…"} onClick={runTest}>Test</button>
        </Row>
      </>}
    </Section>
  );
}

export function SettingsPage(props: PageProps) {
  const { snap, update } = props;
  const s = snap.settings;
  const [mics, setMics] = useState<{ id: string; name: string }[]>([]);
  useEffect(() => void props.attempt(async () => setMics(await invoke("microphones"))), [props.attempt]);
  const micOptions: [string, string][] = [["", "Windows default"], ...mics.map((m): [string, string] => [m.id, m.name])];
  if (s.microphone && mics.length && !mics.some((m) => m.id === s.microphone)) micOptions.push([s.microphone, "Not connected (using default)"]);

  return (
    <>
      <h1>Settings</h1>
      <Section title="Recording">
        <Shortcut {...props} />
        <Row label="How it works"><Select label="Activation" value={s.activation} set={(activation) => update({ activation })} options={[["hold", "Hold while speaking"], ["toggle", "Press to start, press to stop"]]} /></Row>
        <Row label="Microphone"><Select label="Microphone" value={s.microphone ?? ""} set={(m) => update({ microphone: m || null })} options={micOptions} /></Row>
      </Section>
      <Languages {...props} />
      <Section title="Text">
        <Row label="Tidy up text" hint="Off inserts exactly what was recognized and turns off all AI.">
          <Switch label="Tidy up text" on={s.refinement} set={(refinement) => update({ refinement })} />
        </Row>
        <Row label="Insert by" hint={s.insertion === "paste" ? "Uses the clipboard for a moment, then restores it" : "Slower; for apps that block pasting"}>
          <Select label="Insertion method" value={s.insertion} set={(insertion) => update({ insertion })} options={[["paste", "Pasting"], ["type", "Typing"]]} />
        </Row>
        <Row label="Add a space after the text"><Switch label="Add a space after the text" on={s.trailingSpace} set={(trailingSpace) => update({ trailingSpace })} /></Row>
      </Section>
      <Ai {...props} />
      <Section title="History and privacy">
        <Row label="Keep a history of dictations" hint="Text only, on this computer. Audio is never saved.">
          <Switch label="Keep a history of dictations" on={s.history} set={(history) => update({ history })} />
        </Row>
        <Row label="Delete automatically" hint="Shortening this removes older entries right away">
          <Select label="Delete history after" value={String(s.retentionDays ?? "")} set={(d) => update({ retentionDays: d ? Number(d) : null })}
            options={[["1", "After a day"], ["7", "After a week"], ["30", "After 30 days"], ["365", "After a year"], ["", "Never"]]} />
        </Row>
      </Section>
      <Section title="Startup">
        <Row label="Start when I sign in" hint="Opens in the tray, without this window">
          <Switch label="Start when I sign in" on={s.launchAtLogin} set={(launchAtLogin) => update({ launchAtLogin })} />
        </Row>
      </Section>
      <p className="mt-10 text-[13px] text-soft">Sotto {snap.version}. Speech recognition by Telegram's TinyASR. No telemetry.</p>
    </>
  );
}
