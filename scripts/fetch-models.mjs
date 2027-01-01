// Downloads the speech models that ship inside the installer and checks their hashes. Skips files already there.
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const out = join(root, "src-tauri/resources/models");
const revision = /REVISION: &str = "(\w+)"/.exec(readFileSync(join(root, "core/src/models.rs"), "utf8"))[1];
const all = JSON.parse(readFileSync(join(root, "core/src/models.json"), "utf8"));
const bundled = ["en-ru-uk.tzf", "silero_vad.onnx", "tinypar.tpar"];
const ok = (bytes, sha256) => createHash("sha256").update(bytes).digest("hex") === sha256;

mkdirSync(out, { recursive: true });
for (const { file, sha256 } of all.filter((m) => bundled.includes(m.file))) {
  const path = join(out, `${file}.gz`);
  if (existsSync(path) && ok(readFileSync(path), sha256)) continue;
  console.log(`Downloading ${file}`);
  const url = `https://huggingface.co/TelegramMessenger/TinyASR/resolve/${revision}/models/${file}.gz`;
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${url}: HTTP ${response.status}`);
  const bytes = Buffer.from(await response.arrayBuffer());
  if (!ok(bytes, sha256)) throw new Error(`${file}: wrong checksum`);
  writeFileSync(path, bytes);
}
console.log("Speech models are ready.");
