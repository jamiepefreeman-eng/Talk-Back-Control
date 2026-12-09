# Talk Back Control

**Designed by Freeman Creative**

Talk Back Control puts the band's talkback mics on a screen at front of house. Every talkback channel is transcribed live and on its own, and when the music director calls FOH ("hey FOH…", "front of house…") the screen flashes orange, a chime plays and the line is pinned at the top until you acknowledge it.

It runs **fully offline**. The speech model is installed with the app, and no audio or text leaves the computer.

## How it works

```
Audio interface (8–64 inputs)
   │  each talkback mic on its own input
   ▼
Per-channel voice gate  ── cheap level detector, lamp + meter per channel
   │  only audio while someone is talking
   ▼
Whisper worker pool     ── local speech-to-text (Metal GPU on Mac, CPU on Windows)
   │  live preview every second, final line when they stop
   ▼
FOH screen              ── colour-coded feed, keyword highlights, MD → FOH alert, optional OSC
```

- **Several people at once:** each channel has its own gate and its own transcription job. *Channels transcribed at the same time* (Speech engine settings) sets how many run in parallel: 2 is right for most bands, 3–4 on a fast machine.
- **Quick alerts:** keywords are checked on the live preview too, so the alert fires while the MD is still talking.
- **Gets your words right:** add band names, song titles and gear under *Words to expect*. The FOH phrases, highlight words and channel names are fed to the model automatically.

## Using it

1. Patch each talkback mic to its own input on your interface (X32 USB, Focusrite, etc.).
2. Choose the interface at the top left, then set each channel's **Input** number.
3. Press **Start listening**. Talk into each mic and drag the white **Gate** line until the green lamp lights only when someone speaks.
4. Tick **Calls FOH** on the MD's channel (or turn on *Any channel can call FOH*).
5. Press **Space** to acknowledge an alert. Quick replies log your answer in the transcript.

**Save .txt** writes the transcript to `Documents/Talk Back Control/`.

### OSC

Turn on *OSC on FOH call* to send `/talkback/foh "<channel>" "<what was said>"` over UDP. Point it at Bitfocus Companion, QLab or anything else that listens for OSC.

## Installing

Download the latest build from **Actions → Build installers → Artifacts** (or from **Releases** for tagged versions):

- **Mac (Apple Silicon):** the `-mac.pkg` installer (or the `.dmg`). It isn't notarised yet, so if macOS blocks it, right-click the file → **Open**. Allow microphone access when macOS asks.
- **Windows:** `-setup.exe` (or `.msi`).

### Windows note

Windows lists many interfaces as separate stereo pairs (e.g. "Analogue 1 + 2"). If you only see 2 inputs, use your interface's multichannel WDM device if it has one (the X32's X-USB driver can expose all 32), or put talkback mics on the first two inputs.

## Building it yourself

Needs Rust, Node 18+, CMake, and on Windows LLVM/Clang.

```bash
scripts/get-model.sh base.en   # ~150 MB, bundled into the installer
npm install
npm run dev                    # run in development
npm run build                  # make installers
```

Pushing to `main` builds Mac + Windows installers on GitHub Actions. Pushing a version tag (e.g. `0.1.0`) also publishes a Release, or run the workflow by hand with a tag name.

**Model choice:** `base.en` is the default (fast, good accuracy). `small.en` is more accurate but about 3× slower. Run `scripts/get-model.sh small.en` and delete the base file before building, or point *Custom model file* at any Whisper `.bin`.

## Project layout

| Path | What it is |
|---|---|
| `src-tauri/src/engine.rs` | Audio capture, channel split, worker pool, events to the UI |
| `src-tauri/src/gate.rs` | Resampler and per-channel voice gate (unit-tested) |
| `src-tauri/src/osc.rs` | OSC sender |
| `src-tauri/src/settings.rs` | Saved show settings |
| `ui/` | The FOH interface (plain HTML/CSS/JS) |

© 2026 Freeman Creative
