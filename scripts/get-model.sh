#!/usr/bin/env bash
# Downloads the offline speech model that gets bundled into the installer.
# Usage: scripts/get-model.sh [base.en|small.en|tiny.en]
set -euo pipefail
MODEL="${1:-base.en}"
DIR="$(cd "$(dirname "$0")/.." && pwd)/src-tauri/models"
mkdir -p "$DIR"
OUT="$DIR/ggml-$MODEL.bin"
if [ -s "$OUT" ]; then echo "Already have $OUT"; exit 0; fi
echo "Downloading Whisper $MODEL model…"
curl -L --fail --retry 3 -o "$OUT.part" "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-$MODEL.bin"
mv "$OUT.part" "$OUT"
ls -lh "$OUT"
