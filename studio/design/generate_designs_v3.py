#!/usr/bin/env python3
"""FLUX design pass v3: new main application screen for DS Studio."""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent
OUT_DIR = ROOT / "flux-v3"
GENERATOR = Path.home() / ".dsh/skills/local-flux-image-gen/scripts/generate.py"

COMMON = (
    "Desktop application UI design concept for a premium AI-native workbench, main focus workspace. "
    "Layout: slim left vertical icon rail, compact project sidebar, central workspace with one large "
    "task card, an agent conversation thread made of rounded chat bubbles, and a code diff panel, "
    "a right rail with four agent cards with round avatars, a goal progress ring, and a human approval "
    "card with one prominent button, top bar with an empty omni search pill. Generous whitespace, "
    "large rounded corners, soft shadows, subtle glass, calm premium modern product design, clear "
    "hierarchy, icon-only navigation. All labels and captions are blank rounded horizontal bars; "
    "no letters, no words, no numbers, no pseudo-text, no logos, no watermark, no browser chrome, "
    "no device mockup, no photo of a screen, 16:10. "
)

CONCEPTS = {
    "v3-01-focus-dark": COMMON + (
        "Midnight indigo dark canvas with a warm cream right rail, soft sapphire blue accent, "
        "tiny mint and amber highlights, gentle inner glow on the active agent."
    ),
    "v3-02-focus-light": COMMON + (
        "Warm cream and paper-white canvas with deep ink blue left rail and dark typography blocks, "
        "cobalt blue accent, amber highlights, soft daylight studio feel, refined editorial calm."
    ),
}


def generate(name: str, prompt: str) -> dict:
    command = [
        sys.executable, str(GENERATOR), prompt,
        "--model", "flux2-klein-4b", "--quantize", "4", "--steps", "4",
        "--width", "1440", "--height", "896", "--out-dir", str(OUT_DIR), "--name", name, "--json",
    ]
    result = subprocess.run(command, capture_output=True, text=True, check=False)
    if result.returncode != 0:
        return {"name": name, "ok": False, "error": result.stderr[-2000:]}
    try:
        payload = json.loads(result.stdout.strip().splitlines()[-1])
    except json.JSONDecodeError:
        return {"name": name, "ok": False, "error": result.stdout[-2000:] + result.stderr[-2000:]}
    payload["name"] = name
    payload["ok"] = True
    return payload


def main() -> int:
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    results = [generate(name, prompt) for name, prompt in CONCEPTS.items()]
    for item in results:
        print(json.dumps(item, ensure_ascii=False), flush=True)
    (ROOT / "concepts-v3.json").write_text(
        json.dumps(sorted(results, key=lambda item: item["name"]), ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    return 0 if all(item.get("ok") for item in results) else 1


if __name__ == "__main__":
    raise SystemExit(main())
