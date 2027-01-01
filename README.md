# Sotto

Private voice dictation for Windows. Hold a shortcut in any application, speak, let go, and the text appears at the
cursor. Speech is recognized on your computer by [Telegram's TinyASR](https://github.com/dkaraush/tinyasr), on the
processor alone.

- **Shortcut:** hold **Ctrl + Win** (or set press-to-start). **Esc** cancels.
- **Writing modes:** Verbatim, Clean and Technical work locally. Polished and Professional need a language model;
  without one they act like Clean.
- **By app:** the mode can follow the application in use. The overlay always shows which mode applies.
- **Dictionary, history, over 70 languages** (English, Russian and Ukrainian included, others downloaded on request).

> **Note:** Sotto is a personal project, made for fun and learning. It isn't a commercial product, isn't affiliated with
> or endorsed by Telegram or any other company, and isn't meant to harm, target or compete with anyone. It is provided as
> is, without warranty of any kind: use it at your own risk, and check the text before relying on it. Names and trademarks
> belong to their owners.

## Privacy

Audio is never saved or sent. There is no telemetry. The network is used only when you download a language, or turn on
AI rewriting with a service that isn't on this computer, which also needs a separate permission switch. Then the
transcript and your dictionary terms are sent, never audio. "Tidy up text" off disables all AI.

API keys are in Windows Credential Manager. Everything else is in `%LOCALAPPDATA%\app.sotto.desktop`. Logs there hold
timings and errors, never what was said.

## Develop

Needs Node 22+, Rust 1.90+ and a C compiler: either the MSVC build tools or, with the `x86_64-pc-windows-gnu` toolchain,
MinGW-w64. WebView2 comes with Windows.

```
npm install
npm run dev      # fetches the bundled speech models (36 MB) the first time
npm test         # UI, unit and integration tests; the last play real speech through the recognizer
npm run build    # installer in target/release/bundle/nsis
```

Live test, which presses the real shortcut for about 40 seconds (hands off the keyboard meanwhile):

```
npx tauri build --no-bundle --features test-mic
powershell -ExecutionPolicy Bypass -File scripts/e2e.ps1
```

Tests that use the network: `cargo test -p sotto-core --lib -- --ignored`

## How it fits together

| Path | What it does |
|---|---|
| `core/src/asr.rs` | The `SpeechEngine` interface and TinyASR behind it. Replace the recognizer here. |
| `core/src/dictation.rs` | The dictation thread: microphone, recognizer, stop, cancel, reconnect |
| `core/src/{audio,text,refine,hotkey,foreground,inject,store,secrets,models}.rs` | One concern each |
| `src-tauri/src/flow.rs` | One dictation from shortcut to inserted text |
| `src/` | The main window and the overlay (React) |
| `vendor/tinyasr` | TinyASR's source, unmodified, at a fixed commit |

Two recognitions run on the same audio. TinyASR's live session, at its cheapest settings, feeds the preview. Its more
accurate full-context pass works sentence by sentence while you speak and gives the inserted text, so only the last
sentence is left to decode when you stop.

To update TinyASR: replace `vendor/tinyasr`, then the revision in `core/src/models.rs` and the hashes in
`core/src/models.json` (from the Hugging Face repository; the files on GitHub can differ), and run the tests.

## Measured

Intel i7-10750H, Windows 11, no GPU, English.

| What | Result |
|---|---|
| Overlay visible after the shortcut | 26–52 ms |
| Text in the target window after release | 347–376 ms (11.5 s sentence) |
| Final recognition after stopping, 73 clips | median 142 ms, 95th percentile 409 ms, worst 898 ms |
| Word error rate, 73 LibriSpeech clips (481 s) | 7.2%, with simple text normalization |
| Microphone opening | 363–560 ms the first time, then about 85 ms |
| 16 minutes of continuous speech | recognizer process 171–180 MB, 66% of one core, at most 1.2 s behind |
| `sotto.exe` after dictating | 72 MB, not counting the WebView2 processes |
| Installer | 41 MB |

The first two rows come from the live test, which feeds a WAV file in place of the microphone.

`core/examples` has the tools: `bench` (accuracy and speed), `transcribe` (one file, CPU and memory), `mic` (start-up time).

## Troubleshooting

- **Nothing happens on the shortcut:** another program may use it; choose another in Settings. Windows also hides keys
  from Sotto while an administrator window has focus.
- **"Runs as administrator":** Windows blocks input to such windows. The text is on the clipboard; press Ctrl+V.
- **An app ignores the paste:** Settings > Insert by > Typing.
- **Microphone blocked:** Windows Settings > Privacy & security > Microphone > let desktop apps access it.
- **Wrong word again and again:** add it to the dictionary with what it is heard as.
- **SmartScreen warns about the installer:** it isn't code-signed.

Sotto uses TinyASR (Apache 2.0) and Silero VAD (MIT).
