"""Score a live reading of the Kodiak script against its expected results.

    python -I docs/testing/score_reading_script.py transcripts/<run-folder>

Transcripts are matched to script lines in order by text similarity, so a
missed or extra transmission does not shift the rest. Writes score.json and
score.md into the run folder and prints the summary.
"""

import difflib
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
MANIFEST = ROOT / "docs/testing/kodiak-reading-script.jsonl"
# A pair scores its similarity minus PAIR_BASE, so a poor match costs less than
# an unmatched line plus an unmatched transmission (2 * GAP), but a false start
# does not shift its neighbours.
PAIR_BASE = 0.5
GAP = -0.3


def words(text):
    return " ".join(re.findall(r"[a-z0-9]+", (text or "").lower()))


def similarity(a, b):
    return difflib.SequenceMatcher(None, words(a), words(b)).ratio()


def align(lines, clips):
    n, m = len(lines), len(clips)
    score = [[0.0] * (m + 1) for _ in range(n + 1)]
    move = [[None] * (m + 1) for _ in range(n + 1)]
    for i in range(1, n + 1):
        score[i][0], move[i][0] = i * GAP, "line"
    for j in range(1, m + 1):
        score[0][j], move[0][j] = j * GAP, "clip"
    for i in range(1, n + 1):
        for j in range(1, m + 1):
            options = [
                (score[i - 1][j - 1] + similarity(lines[i - 1]["text"], clips[j - 1]["text"]) - PAIR_BASE, "pair"),
                (score[i - 1][j] + GAP, "line"),
                (score[i][j - 1] + GAP, "clip"),
            ]
            score[i][j], move[i][j] = max(options)
    pairs, i, j = [], n, m
    while i or j:
        step = move[i][j]
        if step == "pair":
            pairs.append((i - 1, j - 1)); i -= 1; j -= 1
        elif step == "line":
            pairs.append((i - 1, None)); i -= 1
        else:
            pairs.append((None, j - 1)); j -= 1
    return pairs[::-1]


def grade(expect, result):
    if result is None:
        return "missed"
    kind = result.get("type")
    if expect["type"] == "chat":
        return "correct" if kind == "chat" else "wrong"
    if kind == "intent":
        got = result.get("data", {})
        want = expect["data"]
        if "content" in want:
            return "correct" if got.get("content") == want["content"] else "wrong"
        return "correct" if all(got.get(k) == v for k, v in want.items()) else "wrong"
    if kind == "rejected":
        return "rejected"
    if kind == "chat":
        return "chat"
    return kind or "unknown"


def describe(result):
    if result is None:
        return ""
    kind = result.get("type")
    if kind == "intent":
        data = result.get("data", {})
        return data.get("content") or json.dumps({k: v for k, v in data.items() if k != "transcript"})
    if kind == "rejected":
        return f"rejected {result.get('reason')}: {result.get('detail', '')}"
    return kind


def main(folder):
    folder = pathlib.Path(folder)
    lines = [json.loads(l) for l in MANIFEST.read_text(encoding="utf-8").splitlines() if l.strip()]
    clips = []
    for path in sorted(folder.glob("2*.json")):
        d = json.loads(path.read_text(encoding="utf-8"))
        clips.append({"file": path.name, "started_at": d["started_at"], "text": d.get("text", ""),
                      "kodiak": d["kodiak"], "original": d.get("original_kodiak"),
                      "retry": (d.get("preprocessing") or {}).get("selected"),
                      "signal": d.get("signal") or {}})
    clips.sort(key=lambda c: c["started_at"])
    rows = []
    for li, ci in align(lines, clips):
        line = lines[li] if li is not None else None
        clip = clips[ci] if ci is not None else None
        result = clip["kodiak"] if clip else None
        rows.append({
            "line": line["line"] if line else None,
            "section": line["section"] if line else None,
            "script": line["text"] if line else None,
            "expected": (line["expect"].get("data", {}).get("content") or line["expect"]["type"]) if line else None,
            "heard": clip["text"] if clip else None,
            "first_pass": clip["original"].get("transcript") if clip and clip["original"] else None,
            "result": describe(result),
            "grade": grade(line["expect"], result) if line else "extra",
            "retry": clip["retry"] if clip else None,
            "peak_dbfs": clip["signal"].get("peak_dbfs") if clip else None,
            "overloaded": clip["signal"].get("overloaded") if clip else None,
            "corrections": [(c["heard"], c["read_as"]) for c in (result or {}).get("corrections", [])],
            "file": clip["file"] if clip else None,
        })
    totals = {}
    for r in rows:
        totals[r["grade"]] = totals.get(r["grade"], 0) + 1
    scored = [r for r in rows if r["line"] is not None]
    by_section = {}
    for r in scored:
        s = by_section.setdefault(r["section"], [0, 0])
        s[1] += 1
        s[0] += r["grade"] == "correct"
    peaks = [r["peak_dbfs"] for r in rows if r["peak_dbfs"] is not None]
    summary = {
        "run": folder.name, "lines": len(lines), "transmissions": len(clips), "grades": totals,
        "rescued_by_retry": sum(1 for r in rows if r["retry"] and r["grade"] == "correct"),
        "overloaded": sum(1 for r in rows if r["overloaded"]),
        "peak_dbfs_range": [min(peaks), max(peaks)] if peaks else None,
        "by_section": {k: f"{v[0]}/{v[1]}" for k, v in by_section.items()},
    }
    (folder / "score.json").write_text(json.dumps({"summary": summary, "rows": rows}, indent=1,
                                                  ensure_ascii=False), encoding="utf-8")
    md = [f"# Kodiak reading script: {folder.name}", "",
          f"{totals.get('correct', 0)} of {len(lines)} correct. " + ", ".join(f"{k} {v}" for k, v in sorted(totals.items())), "",
          "| # | Script | Heard | Result | Grade |", "|---|---|---|---|---|"]
    for r in rows:
        md.append(f"| {r['line'] or ''} | {r['script'] or ''} | {r['heard'] or ''} | {r['result']} | {r['grade']}"
                  f"{' (retry)' if r['retry'] else ''} |")
    (folder / "score.md").write_text("\n".join(md) + "\n", encoding="utf-8")
    print(json.dumps(summary, indent=1))
    for r in rows:
        if r["grade"] != "correct" or r["retry"]:
            print(f"{r['line']} [{r['grade']}{', retry' if r['retry'] else ''}] {r['script']!r}\n"
                  f"     heard {r['heard']!r}" + (f" first {r['first_pass']!r}" if r['first_pass'] else "")
                  + f"\n     -> {r['result']} peak {r['peak_dbfs']}")


if __name__ == "__main__":
    main(sys.argv[1])
