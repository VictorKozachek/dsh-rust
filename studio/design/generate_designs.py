#!/usr/bin/env python3
"""Generate DS Studio design concepts with the local FLUX skill."""

from __future__ import annotations

import concurrent.futures
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent
OUT_DIR = ROOT / "flux"
GENERATOR = Path.home() / ".dsh/skills/local-flux-image-gen/scripts/generate.py"

CONCEPTS = {
    "concept-01-refined": (
        "High-fidelity desktop IDE user interface concept for an AI-native development studio. "
        "Keep the familiar structure of a professional code editor: slim top bar, narrow left "
        "activity rail, project tree sidebar with sessions, workspaces, kanban and files, central "
        "editor with tabs, compact bottom panel with terminal and tests, right inspector with git, "
        "tracker, database and plugin sections, subtle status bar. Dark charcoal-indigo theme, soft "
        "sapphire blue accent with tiny mint and amber highlights, generous spacing, clear visual "
        "hierarchy, minimal borders, crisp 1px dividers, subtle hover glow, premium calm productivity "
        "app, modern flat design with soft depth. Desktop app UI concept, 16:10, labels as thin grey "
        "placeholder lines, no readable text, no letters, no numbers, no watermark, no browser chrome, "
        "no device mockup, no photo of a screen."
    ),
    "concept-02-focus": (
        "High-fidelity desktop application UI concept for an AI-native IDE with a calm human-in-the-loop "
        "focus. Slim vertical icon rail on far left; narrow project sidebar; central workspace showing "
        "one active task card, an AI agent conversation thread and a code diff preview; calm right rail "
        "with team agents (orchestrator, designer, developer, reviewer, tester) as small status cards, "
        "goal progress and a human approval prompt; collapsible bottom drawer; top command/search bar. "
        "Deep warm charcoal and midnight blue, muted lavender and soft amber accents, gentle glow on the "
        "active agent, generous whitespace, layered glass panels, rounded corners, fine dividers, premium "
        "productivity app, calm and intuitive, uncluttered. Desktop UI concept, 16:10, labels as thin "
        "grey placeholder lines, no readable text, no letters, no numbers, no watermark, no browser "
        "chrome, no device mockup, no photo of a screen."
    ),
    "concept-03-command": (
        "High-fidelity desktop application UI concept: an AI team command center for a software project. "
        "Slim left navigation rail, top goal and progress header, central kanban board with wide task "
        "cards in several columns, right rail with team agent avatars and statuses, a live activity feed, "
        "approvals and budget, a small timeline. Calm dark theme, deep slate and ink blue, soft cyan, amber "
        "and coral accents, elegant card design, clear hierarchy, generous spacing, human-friendly, "
        "approachable, not developer-only, modern minimal. Desktop UI concept, 16:10, labels as thin grey "
        "placeholder lines, no readable text, no letters, no numbers, no watermark, no browser chrome, "
        "no device mockup, no photo of a screen."
    ),
    "concept-04-workbench": (
        "High-fidelity desktop UI concept for a universal AI-native workbench, a more intuitive alternative "
        "to a traditional IDE. One large command canvas in the center with an omni search bar, a stack of "
        "rich task cards and an inline AI assistant panel; collapsible left workspace explorer; a right "
        "panel showing a visual graph of project, agents and goals plus a design asset preview card; slim "
        "bottom timeline strip. Deep graphite and indigo, soft cream glass cards, cool blue accent, warm "
        "amber highlights, spacious bento-like layout, clear visual hierarchy, approachable and human, "
        "modern desktop app. Desktop UI concept, 16:10, labels as thin grey placeholder lines, no readable "
        "text, no letters, no numbers, no watermark, no browser chrome, no device mockup, no photo of a "
        "screen."
    ),
}


def generate(name: str, prompt: str) -> dict:
    command = [
        sys.executable,
        str(GENERATOR),
        prompt,
        "--model",
        "flux2-klein-4b",
        "--quantize",
        "4",
        "--steps",
        "4",
        "--width",
        "1440",
        "--height",
        "896",
        "--out-dir",
        str(OUT_DIR),
        "--name",
        name,
        "--json",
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
    results = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        futures = [pool.submit(generate, name, prompt) for name, prompt in CONCEPTS.items()]
        for future in concurrent.futures.as_completed(futures):
            item = future.result()
            results.append(item)
            print(json.dumps(item, ensure_ascii=False), flush=True)
    (ROOT / "concepts.json").write_text(
        json.dumps(sorted(results, key=lambda item: item["name"]), ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    return 0 if all(item.get("ok") for item in results) else 1


if __name__ == "__main__":
    raise SystemExit(main())
