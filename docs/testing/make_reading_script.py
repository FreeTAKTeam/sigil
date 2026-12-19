"""Build the Kodiak reading script: a phone page and its expected results.

Every MECP code once, with rotating severities, plus structured values,
contact reports and chat. Each line is checked with the real classifier
(target/release/examples/kodiak_text.exe) so the page only asks for phrases
Kodiak accepts; the expected result goes into the manifest used for scoring.

    cargo build --release -p kodiak-intent --example kodiak_text
    python -I docs/testing/make_reading_script.py
"""

import html
import json
import pathlib
import re
import subprocess
import sys
import tomllib

ROOT = pathlib.Path(__file__).resolve().parents[2]
VOCABULARY = ROOT / "crates/kodiak-intent/vocabularies/mecp/v1.toml"
CLASSIFIER = ROOT / "target/release/examples/kodiak_text.exe"
OUT = ROOT / "docs/testing"
SEVERITIES = ["mayday", "urgent", "safety", "routine"]
SECTIONS = {
    "M": "Medical", "T": "Terrain / infrastructure", "W": "Weather / environment",
    "S": "Supplies", "P": "Position / movement", "C": "Coordination",
    "R": "Response", "D": "Drill / test", "L": "Life / leisure",
    "X": "Threat / security", "H": "Have / offer resources", "B": "Beacon",
}
# Codes whose label is not a phrase on its own.
SPOKEN = {
    "R03": ["eta fifteen minutes"],
    "H07": ["have shelter, space for four"],
    "P05": ["at gps coordinates forty five point five, minus seventy three point five"],
}
EXTRA = [
    ("Structured values", "mayday, injured, three people, callsign Bravo six"),
    ("Structured values", "urgent, need water, five people, language French"),
    ("Structured values", "routine, en route to rendezvous, callsign Alpha two"),
    ("Structured values", "safety, area unsafe, avoid, callsign Charlie one"),
    ("Structured values", "urgent, need transport, two people, language Spanish"),
    ("Structured values", "mayday, trapped, four people, building collapsed"),
    ("Contact reports", "hostile, three hundred meters, six o'clock"),
    ("Contact reports", "friendly, two persons, one hundred meters, twelve o'clock"),
    ("Contact reports", "unknown, half a kilometer, three o'clock"),
    ("Contact reports", "hostile, two vehicles, five hundred meters, nine o'clock"),
    ("Contact reports", "friendly, fifty meters, ten o'clock"),
    ("Contact reports", "unknown, two hundred meters, four o'clock"),
]
CHAT = [
    "Radio check, how do you read me",
    "We are leaving the car park now",
    "The weather is getting worse up here",
    "See you at the meeting point in ten minutes",
]


def classify(texts):
    run = subprocess.run([str(CLASSIFIER)], input="\n".join(texts) + "\n",
                         capture_output=True, text=True, check=True, encoding="utf-8")
    decoder, s, i, out = json.JSONDecoder(), run.stdout, 0, []
    while True:
        rest = s[i:].lstrip()
        if not rest:
            return out
        value, n = decoder.raw_decode(rest)
        i = len(s) - len(rest) + n
        out.append(value)


def candidates(code):
    if code["code"] in SPOKEN:
        return SPOKEN[code["code"]]
    label = re.sub(r"\[.*?\]", "", code["label"]).lower()
    first = re.split(r" / | - ", label)[0].strip()
    return [first, label.replace(" / ", " ").replace(" - ", " ").strip(), *code["phrases"]]


def main():
    vocabulary = tomllib.load(VOCABULARY.open("rb"))
    lines = []
    for index, code in enumerate(vocabulary["codes"]):
        severity = SEVERITIES[index % 4]
        level = SEVERITIES.index(severity)
        wanted = f"MECP/{level}/{code['code']}"
        options = list(dict.fromkeys(candidates(code)))
        results = classify([f"Kodiak, {severity}, {phrase}." for phrase in options])
        for phrase, result in zip(options, results):
            content = result.get("data", {}).get("content", "")
            if result.get("type") == "intent" and content.split(" ")[0] == wanted:
                lines.append((SECTIONS[code["code"][0]], f"Kodiak, {severity}, {phrase}.", result))
                break
        else:
            sys.exit(f"no accepted phrase for {code['code']}: {options}")
    for section, text in EXTRA:
        lines.append((section, f"Kodiak, {text}.", None))
    for text in CHAT:
        lines.append(("Chat (no Kodiak)", f"{text}.", None))
    pending = [i for i, line in enumerate(lines) if line[2] is None]
    for i, result in zip(pending, classify([lines[i][1] for i in pending])):
        if result.get("type") not in ("intent", "chat"):
            sys.exit(f"rejected: {lines[i][1]} -> {result.get('reason')} {result.get('detail')}")
        lines[i] = (lines[i][0], lines[i][1], result)

    manifest = []
    for number, (section, text, result) in enumerate(lines, 1):
        expect = {"type": result["type"]}
        if result["type"] == "intent":
            expect["intent"] = result["intent"]
            data = dict(result["data"])
            data.pop("transcript", None)
            expect["data"] = data
        manifest.append({"line": number, "section": section, "text": text, "expect": expect})
    versions = lines[0][2].get("vocabularies", {})
    (OUT / "kodiak-reading-script.jsonl").write_text(
        "".join(json.dumps(m, ensure_ascii=False) + "\n" for m in manifest), encoding="utf-8")
    (OUT / "kodiak-reading-script.html").write_text(page(manifest, versions), encoding="utf-8")
    print(f"{len(manifest)} lines, vocabularies {versions}")


SUBTITLES = {
    "Medical": "Injury, illness and casualty codes",
    "Terrain / infrastructure": "Roads, buildings, hazards and incidents",
    "Weather / environment": "Weather & environment event codes",
    "Supplies": "What you need",
    "Position / movement": "Where you are and where you are going",
    "Coordination": "Requests and questions",
    "Response": "Answers to a report",
    "Drill / test": "Exercises and corrections",
    "Life / leisure": "Everyday messages",
    "Threat / security": "Danger and security",
    "Have / offer resources": "What you can give",
    "Beacon": "Distress beacon",
    "Structured values": "People, callsign and language in one report",
    "Contact reports": "Contact: affiliation, distance and clock bearing",
    "Chat (no Kodiak)": "Plain speech, sent as chat",
}
LEVELS = {"mayday": 0, "urgent": 1, "safety": 2, "routine": 3}


def page(manifest, versions):
    parts, section = [], None
    for m in manifest:
        if m["section"] != section:
            if section is not None:
                parts.append("</section>")
            section = m["section"]
            parts.append(
                f'<section><p class="eyebrow">R3AKT&nbsp;&nbsp;/&nbsp;&nbsp;KODIAK READING SCRIPT</p>'
                f'<h2>{html.escape(section)}</h2>'
                f'<p class="sub">{html.escape(SUBTITLES.get(section, ""))}</p>')
        expect = m["expect"]
        content = expect.get("data", {}).get("content", "")
        if content.startswith("MECP/"):
            tag = content.split("/")[2].split(" ")[0]
        elif expect["type"] == "chat":
            tag = "CHAT"
        else:
            tag = "CONT"
        text = html.escape(m["text"])
        text = re.sub(r"\b(mayday|urgent|safety|routine)\b(,?)",
                      lambda w: f'<b class="sev s{LEVELS[w.group(1)]}">{w.group(1)}{w.group(2)}</b>',
                      text, count=1)
        result = content or expect.get("intent") or "chat"
        parts.append(
            f'<button class="line" data-n="{m["line"]}"><span class="code">{tag}</span>'
            f'<span class="t">{text}</span>'
            f'<span class="c">#{m["line"]} &middot; {html.escape(result)}</span></button>')
    parts.append("</section>")
    stamp = ", ".join(f"{k} {v}" for k, v in sorted(versions.items()))
    return TEMPLATE.replace("{{CARDS}}", "\n".join(parts)).replace(
        "{{COUNT}}", str(len(manifest))).replace("{{VERSIONS}}", html.escape(stamp))


TEMPLATE = """<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="theme-color" content="#111b26">
<title>Kodiak reading script</title>
<style>
  :root { --bg: #111b26; --row-a: #1b2f3f; --row-b: #1a2636; --panel: #213649;
    --accent: #5ce8d6; --fg: #f3f6fb; --muted: #b9e3e6; --dim: #7f97a6; --rule: #3a4d5c; }
  * { box-sizing: border-box; }
  html { background: var(--bg); }
  body { margin: 0; color: var(--fg); border-top: 8px solid var(--accent);
    font: 18px/1.35 system-ui, -apple-system, "Segoe UI", Roboto, sans-serif; }
  header { position: sticky; top: 0; z-index: 2; background: var(--bg);
    padding: 10px 18px 10px; border-bottom: 1px solid var(--rule); }
  .top { display: flex; justify-content: space-between; align-items: baseline;
    font-size: 15px; font-weight: 700; color: var(--accent); letter-spacing: .04em; }
  .top button { font: inherit; font-weight: 600; color: var(--muted); background: none; border: 0; padding: 0; }
  .bar { height: 6px; background: var(--row-b); border-radius: 3px; margin-top: 8px; overflow: hidden; }
  .bar i { display: block; height: 100%; width: 0; background: var(--accent); }
  main { padding: 0 16px 45vh; max-width: 680px; margin: 0 auto; }
  .eyebrow { margin: 34px 2px 0; font-size: 15px; font-weight: 700; color: var(--accent); letter-spacing: .05em; }
  h2 { margin: 2px 0 4px; font-size: 46px; line-height: 1.05; font-weight: 800; letter-spacing: -.01em; }
  .sub { margin: 0 2px 18px; font-size: 19px; color: var(--muted); }
  .line { display: grid; grid-template-columns: 3.6em 1fr; gap: 2px 12px; width: 100%;
    text-align: left; font: inherit; color: inherit; border: 2px solid transparent;
    border-radius: 12px; padding: 14px 14px 12px; margin: 0 0 8px; scroll-margin-top: 80px; }
  .line:nth-of-type(odd) { background: var(--row-a); }
  .line:nth-of-type(even) { background: var(--row-b); }
  .code { grid-row: span 2; font: 700 22px/1.3 ui-monospace, "Cascadia Mono", Menlo, monospace; color: var(--accent); }
  .t { font-size: 23px; line-height: 1.3; }
  .c { font: 13px ui-monospace, Menlo, monospace; color: var(--dim); }
  .sev { font-weight: 700; padding: 1px 7px; border-radius: 6px; }
  .s0 { background: #532a33; color: #ffd9df; } .s1 { background: #4a3d28; color: #ffe0a3; }
  .s2 { background: #20433a; color: #c9f5e2; } .s3 { background: #2a3a55; color: #dbe6ff; }
  .line.next { border-color: var(--accent); }
  .line.done { opacity: .38; }
  .panel { background: var(--panel); border-radius: 16px; padding: 16px 18px; margin: 22px 0 8px; }
  .panel .eyebrow { margin: 0 0 6px; }
  .panel ul { margin: 0; padding-left: 20px; color: var(--muted); font-size: 17px; }
  .panel li { margin: 5px 0; }
  .chips { display: grid; grid-template-columns: repeat(4, 1fr); gap: 8px; margin: 14px 0 4px; }
  .chips span { border-radius: 8px; padding: 8px 6px; text-align: center; font-weight: 700; font-size: 16px; }
  footer { border-top: 1px solid var(--rule); margin-top: 26px; padding-top: 14px; color: var(--muted);
    font-size: 15px; }
</style>
</head>
<body>
<header>
  <div class="top"><span id="count">0 of {{COUNT}} read</span>
    <button id="reset" type="button">Start over</button></div>
  <div class="bar"><i id="bar"></i></div>
</header>
<main>
<div class="panel">
  <p class="eyebrow">HOW TO READ</p>
  <ul>
    <li>One line per transmission: press PTT, wait a moment, read the line, release.</li>
    <li>Leave 2 to 3 seconds between transmissions.</li>
    <li>Tap a line after reading it. The next one is outlined and scrolls into view.</li>
    <li>Speak normally. Don't repeat a line that went wrong; just go on.</li>
    <li>Severities rotate for testing; they don't match the event.</li>
    <li>The small grey text is the expected result. Don't read it.</li>
  </ul>
  <div class="chips"><span class="s0">0 Mayday</span><span class="s1">1 Urgent</span>
    <span class="s2">2 Safety</span><span class="s3">3 Routine</span></div>
</div>
{{CARDS}}
<footer>Expected results checked against {{VERSIONS}}.</footer>
</main>
<script>
  const key = "kodiak-reading-script";
  const lines = [...document.querySelectorAll(".line")];
  let done = new Set(JSON.parse(localStorage.getItem(key) || "[]"));
  function render(scroll) {
    lines.forEach(b => b.classList.toggle("done", done.has(b.dataset.n)));
    const next = lines.find(b => !done.has(b.dataset.n));
    lines.forEach(b => b.classList.toggle("next", b === next));
    document.getElementById("count").textContent = done.size + " of " + lines.length + " read";
    document.getElementById("bar").style.width = (100 * done.size / lines.length) + "%";
    localStorage.setItem(key, JSON.stringify([...done]));
    if (scroll && next) next.scrollIntoView({ behavior: "smooth", block: "start" });
  }
  lines.forEach(b => b.addEventListener("click", () => {
    done.has(b.dataset.n) ? done.delete(b.dataset.n) : done.add(b.dataset.n);
    render(done.has(b.dataset.n));
  }));
  document.getElementById("reset").addEventListener("click", () => {
    if (confirm("Clear all ticks and start over?")) { done = new Set(); render(true); }
  });
  render(done.size > 0);
</script>
</body>
</html>
"""

if __name__ == "__main__":
    main()
