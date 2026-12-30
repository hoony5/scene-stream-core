"""Render sanitized, measured demo receipts as a README graphic (not a screenshot)."""
import json
from pathlib import Path
from xml.sax.saxutils import escape

root = Path(__file__).resolve().parents[1]
data = json.loads((root / "docs/demo-results.json").read_text(encoding="utf-8"))
rows = data["results"]
if [row["backend"] for row in rows] != ["sqlite", "postgres"]:
    raise ValueError("Expected two backend receipts in order")
parts = ['<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1040 398" role="img" aria-labelledby="title desc">',
         '<title id="title">Scene Stream: actual record and query demo results</title>',
         '<desc id="desc">Synthetic scene recorded and queried through both storage backends; measured values shown below.</desc>',
         '<rect width="1040" height="398" rx="20" fill="#111827"/>',
         '<g font-family="Arial, sans-serif" fill="#f8fafc">',
         '<text x="32" y="49" font-size="26" font-weight="700">Scene Stream / recording demo</text>',
         '<text x="32" y="76" font-size="15" fill="#94a3b8">Actual CLI receipts · synthetic metadata · no desktop capture</text>']
for i, row in enumerate(rows):
    x = 32 + i * 498
    label = "SQLite / bundled" if i == 0 else "PostgreSQL / local 19.0"
    status = escape(row["result"])
    color = "#5eead4" if status == "PASS" else "#fca5a5"
    parts.extend([f'<rect x="{x}" y="105" width="478" height="241" rx="12" fill="#1e293b" stroke="#334155"/>',
                  f'<text x="{x+20}" y="139" font-size="20" font-weight="700">{label}</text>',
                  f'<text x="{x+458}" y="139" text-anchor="end" font-size="16" fill="{color}" font-weight="700">{status}</text>'])
    for j, (label, value) in enumerate((("Input batches", row["input_batches"]), ("Committed events", row["committed"]), ("Child x-coordinate", row["child_x"]), ("Children / queried events", f'{row["children"]} / {row["events"]}'), ("Recorder closed", str(row["closed"]).lower()))):
        y = 178 + j * 35
        parts.extend([f'<text x="{x+20}" y="{y}" fill="#cbd5e1" font-size="16">{label}</text>',
                      f'<text x="{x+458}" y="{y}" text-anchor="end" font-family="Consolas, monospace" font-size="17">{escape(str(value))}</text>'])
parts.append(f'<text x="32" y="376" font-size="13" fill="#94a3b8">{escape(data["date"])} · base {escape(data["base_revision"])} · {escape(data["host"])} · PG independent SQL event count: {data["independent_postgres_event_count"]}</text></g></svg>')
(root / "docs/demo-results.svg").write_text("\n".join(parts) + "\n", encoding="utf-8")
