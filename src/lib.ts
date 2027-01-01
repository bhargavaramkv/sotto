export type Mode = "verbatim" | "clean" | "polished" | "professional" | "technical";
export type AppKind = "ide" | "terminal" | "email" | "chat" | "aiChat" | "editor" | "other";
export type Provider = "ollama" | "openAi" | "anthropic";

export interface Settings {
  shortcut: number[];
  activation: "hold" | "toggle";
  microphone: string | null;
  language: string;
  mode: Mode;
  refinement: boolean;
  ai: { enabled: boolean; provider: Provider; baseUrl: string; model: string; cloudConsent: boolean };
  contextAware: boolean;
  kindModes: Partial<Record<AppKind, Mode>>;
  appRules: { exe: string; mode: Mode }[];
  insertion: "paste" | "type";
  trailingSpace: boolean;
  history: boolean;
  retentionDays: number | null;
  launchAtLogin: boolean;
}

export interface LanguagePack { file: string; languages: string[]; size: number; installed: boolean }

export interface Snapshot {
  settings: Settings;
  shortcutLabel: string[];
  languages: LanguagePack[];
  hasKey: boolean;
  aiIsLocal: boolean;
  week: { dictations: number; words: number; durationMs: number };
  version: string;
}

export interface Entry {
  id: number; createdAt: number; raw: string; text: string; mode: Mode; app: string; durationMs: number; aiModel: string | null;
}

export interface Term { id: number; term: string; heardAs: string[] }

export const MODES: { id: Mode; name: string; about: string; ai: boolean; example: string }[] = [
  { id: "verbatim", name: "Verbatim", about: "Your words, untouched. Only your dictionary applies.", ai: false, example: "Um, so the the build is failing again." },
  { id: "clean", name: "Clean", about: "Drops um, uh and stutters. Keeps your wording.", ai: false, example: "So the build is failing again." },
  { id: "technical", name: "Technical", about: "Clean, and writes names like C#, .NET and REST API properly.", ai: false, example: "The ASP.NET build is failing again." },
  { id: "polished", name: "Polished", about: "Smoother sentences, same meaning.", ai: true, example: "The build is failing again." },
  { id: "professional", name: "Professional", about: "Clear business writing.", ai: true, example: "I wanted to let you know that the build is failing again." },
];

export const modeName = (m: Mode) => MODES.find((x) => x.id === m)!.name;

export const KINDS: { id: AppKind; name: string; about: string }[] = [
  { id: "ide", name: "Code editors", about: "VS Code, Visual Studio, JetBrains" },
  { id: "terminal", name: "Terminals", about: "Line breaks become spaces, so nothing runs by itself" },
  { id: "aiChat", name: "AI assistants", about: "ChatGPT, Claude, Gemini, Copilot" },
  { id: "email", name: "Email", about: "Outlook, Gmail, Thunderbird" },
  { id: "chat", name: "Chat", about: "Teams, Slack, Discord, WhatsApp" },
  { id: "editor", name: "Plain text editors", about: "Notepad, Notepad++" },
];

export const PROVIDERS: Record<Provider, { name: string; baseUrl: string; model: string; models: string[]; key: boolean }> = {
  ollama: { name: "Ollama, on this computer", baseUrl: "http://localhost:11434", model: "", models: [], key: false },
  openAi: { name: "OpenAI or compatible", baseUrl: "https://api.openai.com/v1", model: "", models: [], key: true },
  anthropic: {
    name: "Anthropic", baseUrl: "https://api.anthropic.com", model: "claude-opus-5-6",
    models: ["claude-opus-5-6", "claude-sonnet-5-6", "claude-haiku-5-5"], key: true,
  },
};

const names = new Intl.DisplayNames(["en"], { type: "language" });

/** "sr-Latn" → "Serbian (Latin)". The model files also use codes that aren't standard, like "no-Bokmål". */
export function languageName(code: string): string {
  const [base, ...rest] = code.split("-");
  const name = names.of(base) ?? base;
  if (!rest.length) return name;
  const variant = rest.map((r) => (/^[A-Z][a-z]{3}$/.test(r) ? (new Intl.DisplayNames(["en"], { type: "script" }).of(r) ?? r) : r)).join(", ");
  return `${name} (${variant})`;
}

export function hostOf(url: string): string {
  try { return new URL(url).host || url; } catch { return url; }
}

export const splitList = (s: string) => s.split(",").map((x) => x.trim()).filter(Boolean);

export function clock(ms: number): string {
  const s = Math.floor(ms / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

export function dayLabel(ms: number, now = Date.now()): string {
  const start = (t: number) => new Date(t).setHours(0, 0, 0, 0);
  const days = Math.round((start(now) - start(ms)) / 86_400_000);
  if (days === 0) return "Today";
  if (days === 1) return "Yesterday";
  return new Date(ms).toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long" });
}

export const count = (n: number, one: string) => `${n.toLocaleString()} ${one}${n === 1 ? "" : "s"}`;
