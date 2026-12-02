"""Invoices and payslips for the persistent demo's business expenses.

The generator pays the scenario's recurring bills (rent, payroll, hosting,
tax advisor, contractor, hardware) from the organization's wallets and
records each payment in demo-summary.json (`stress.expense_events`). This
seed gives every such payment what a bookkeeper keeps with it: a note naming
the bill, a category tag, and the bill itself as a PDF attachment, built here
from the scenario's vendor data. Every document says it is a sample.

    KASSIBER_RUST_BIN=... python3 -I -c 'import runpy,sys; sys.path.insert(0, "."); \
        runpy.run_module("dev.regtest.expense_documents_seed", run_name="__main__")' \
        --demo-home ~/.kassiber/regtest-demo

Idempotent: a finished seed leaves expense-documents-seed.json and is not
repeated, so a reviewed or edited demo book keeps its changes.
"""
from __future__ import annotations

import argparse
import json
import os
import sqlite3
import tempfile
from datetime import datetime, timedelta, timezone
from decimal import Decimal
from pathlib import Path

from tests.integration import cli as cli_runner

ROOT = Path(__file__).resolve().parents[2]
SCENARIO = ROOT / "dev" / "regtest" / "scenarios" / "full_accounting.json"
RECEIPT = "expense-documents-seed.json"

# The organization the bills are addressed to (the scenario's workspace).
CUSTOMER = ("Muster Rösterei GmbH", "Hauptstraße 1", "4020 Linz, Österreich", "UID ATU00000000")

CATEGORY = {
    "payroll": ("Payroll", "LA"),
    "rent": ("Rent", "HI"),
    "cloud": ("Hosting", "NH"),
    "tax_prep": ("Tax advisor", "HP"),
    "contractor": ("Contractor", "LN"),
    "equipment": ("Hardware", "BB"),
}

MONTHS_DE = ["Jänner", "Februar", "März", "April", "Mai", "Juni", "Juli", "August",
             "September", "Oktober", "November", "Dezember"]


# ---- PDF ---------------------------------------------------------------------------------------

def _pdf_text(value: str) -> str:
    """A PDF string literal in WinAnsi (cp1252), escaped."""
    out = []
    for byte in value.encode("cp1252"):
        char = chr(byte)
        if char in "()\\":
            out.append("\\" + char)
        elif 32 <= byte < 127:
            out.append(char)
        else:
            out.append(f"\\{byte:03o}")
    return "(" + "".join(out) + ")"


class Page:
    def __init__(self) -> None:
        self.ops: list[str] = []

    def text(self, x: float, y: float, value: str, *, size: float = 10, bold: bool = False,
             gray: float = 0.0, right: bool = False) -> None:
        if right:
            # Helvetica averages ~0.5 em per glyph; digits are exactly 0.556 em.
            x -= len(value) * size * 0.54
        font = "F2" if bold else "F1"
        self.ops.append(f"{gray:.2f} g BT /{font} {size:.1f} Tf {x:.1f} {y:.1f} Td {_pdf_text(value)} Tj ET")

    def rule(self, x1: float, y: float, x2: float, *, gray: float = 0.75, width: float = 0.6) -> None:
        self.ops.append(f"{gray:.2f} G {width:.1f} w {x1:.1f} {y:.1f} m {x2:.1f} {y:.1f} l S")

    def box(self, x: float, y: float, w: float, h: float, *, gray: float) -> None:
        self.ops.append(f"{gray:.2f} g {x:.1f} {y:.1f} {w:.1f} {h:.1f} re f")

    def pdf(self, title: str) -> bytes:
        stream = "\n".join(self.ops).encode("latin-1")
        objects = [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] "
            b"/Resources << /Font << /F1 4 0 R /F2 5 0 R >> >> /Contents 6 0 R >>",
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>",
            b"<< /Length " + str(len(stream)).encode() + b" >>\nstream\n" + stream + b"\nendstream",
            b"<< /Title " + _pdf_text(title).encode("latin-1") + b" /Producer (Kassiber demo) >>",
        ]
        out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
        offsets = []
        for number, body in enumerate(objects, start=1):
            offsets.append(len(out))
            out += f"{number} 0 obj\n".encode() + body + b"\nendobj\n"
        xref = len(out)
        out += f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n".encode()
        for offset in offsets:
            out += f"{offset:010d} 00000 n \n".encode()
        out += (f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R /Info {len(objects)} 0 R >>\n"
                f"startxref\n{xref}\n%%EOF\n").encode()
        return bytes(out)


def _eur(value: Decimal) -> str:
    whole, cents = f"{value.quantize(Decimal('0.01')):.2f}".split(".")
    groups = []
    while len(whole) > 3:
        groups.insert(0, whole[-3:])
        whole = whole[:-3]
    groups.insert(0, whole)
    return f"€ {'.'.join(groups)},{cents}"


def _date(value: datetime) -> str:
    return value.strftime("%d.%m.%Y")


def document(expense: dict, event: dict, number: str, issued: datetime, paid: datetime) -> tuple[bytes, str]:
    """The bill for one payment, as a one-page PDF, and its title."""
    gross = Decimal(str(event["amount_eur"]))
    year, month = (int(part) for part in event["period"].split("-"))
    period = f"{MONTHS_DE[month - 1]} {year}"
    if event["expense"] == "tax_prep":
        # The advisor bills the quarter that ended before this month's bill.
        year, month = (year, month - 2) if month > 2 else (year - 1, month + 10)
        period = f"{(month - 1) // 3 + 1}. Quartal {year}"
    payslip = expense["document"] == "payslip"
    title = ("Gehaltsabrechnung " if payslip else "Rechnung ") + number
    page = Page()
    page.box(0, 806, 595, 36, gray=0.93)
    page.text(56, 819, "BEISPIELDOKUMENT · Demodaten aus Kassiber, keine echte " + ("Abrechnung" if payslip else "Rechnung"),
              size=8.5, gray=0.35)
    issuer = CUSTOMER[0] if payslip else expense["vendor"]
    page.text(56, 760, issuer, size=15, bold=True)
    page.text(56, 744, (", ".join(CUSTOMER[1:3])) if payslip else expense["vendor_address"], size=9, gray=0.35)
    page.text(539, 760, "GEHALTSABRECHNUNG" if payslip else "RECHNUNG", size=13, bold=True, right=True)

    if payslip:
        page.text(56, 690, "Mitarbeiterin", size=8, gray=0.45)
        page.text(56, 676, expense["vendor"].split(": ", 1)[-1], size=10.5)
        page.text(56, 662, expense["vendor_address"], size=9, gray=0.35)
    else:
        page.text(56, 690, "Rechnungsempfänger", size=8, gray=0.45)
        for index, line in enumerate(CUSTOMER):
            page.text(56, 676 - index * 14, line, size=10.5 if index == 0 else 9.5, gray=0.0 if index == 0 else 0.3)

    meta = [("Abrechnungsnummer" if payslip else "Rechnungsnummer", number),
            ("Datum", _date(issued)),
            ("Zeitraum" if payslip else "Leistungszeitraum", period)]
    if not payslip:
        meta.append(("Fällig", _date(issued + timedelta(days=14))))
    for index, (label, value) in enumerate(meta):
        page.text(360, 690 - index * 16, label, size=8.5, gray=0.45)
        page.text(539, 690 - index * 16, value, size=9.5, right=True)

    top = 590
    page.rule(56, top + 14, 539, gray=0.2, width=0.8)
    page.text(56, top, "Pos.", size=8.5, bold=True)
    page.text(90, top, "Beschreibung", size=8.5, bold=True)
    page.text(539, top, "Betrag", size=8.5, bold=True, right=True)
    page.rule(56, top - 8, 539)
    vat = Decimal(str(expense.get("vat_percent") or "0"))
    net = (gross / (1 + vat / 100)).quantize(Decimal("0.01")) if not payslip else gross
    page.text(56, top - 26, "1", size=10)
    page.text(90, top - 26, expense["item"], size=10)
    page.text(90, top - 40, period, size=8.5, gray=0.45)
    page.text(539, top - 26, _eur(net), size=10, right=True)
    page.rule(56, top - 54, 539)

    y = top - 76
    rows = []
    if payslip:
        rows.append(("Auszahlungsbetrag (netto)", _eur(gross), True))
    else:
        rows.append(("Nettobetrag", _eur(net), False))
        if vat > 0:
            rows.append((f"Umsatzsteuer {vat:.0f} %", _eur(gross - net), False))
        rows.append(("Gesamtbetrag", _eur(gross), True))
    for label, value, strong in rows:
        page.text(360, y, label, size=10, bold=strong)
        page.text(539, y, value, size=10, bold=strong, right=True)
        y -= 18
    if expense.get("vat_note"):
        page.text(56, y - 6, expense["vat_note"], size=8.5, gray=0.4)
        y -= 18

    y -= 34
    page.box(56, y - 58, 483, 74, gray=0.96)
    page.text(68, y, "Zahlung", size=9, bold=True)
    page.text(68, y - 16, f"Bezahlt am {_date(paid)} in Bitcoin: {Decimal(event['amount_btc']).normalize():f} BTC",
              size=9.5)
    page.text(68, y - 31, "Transaktion", size=8, gray=0.45)
    page.text(68, y - 44, event["txid"], size=7.6, gray=0.2)

    page.rule(56, 92, 539)
    page.text(56, 76, issuer + " · " + (", ".join(CUSTOMER[1:3]) if payslip else expense["vendor_address"]),
              size=7.5, gray=0.45)
    page.text(56, 64, "Dieses Dokument ist ein Beispiel im Kassiber-Demobuch. Personen und Firmen sind erfunden.",
              size=7.5, gray=0.45)
    return page.pdf(title), title


def _pdf_quarter(period: str) -> str:
    """The quarter that ended before `period` (YYYY-MM)'s bill, as "2 2025"."""
    year, month = (int(part) for part in period.split("-"))
    year, month = (year, month - 2) if month > 2 else (year - 1, month + 10)
    return f"{(month - 1) // 3 + 1} {year}"


# ---- seed --------------------------------------------------------------------------------------

def seed(home: Path) -> dict:
    home = home.resolve()
    receipt_path = home / RECEIPT
    if receipt_path.exists():
        previous = json.loads(receipt_path.read_text())
        if previous.get("synthetic") and previous.get("documents"):
            return previous
        raise ValueError("Incomplete expense-document seed; rebuild the dedicated demo book.")
    summary = json.loads((home / "demo-summary.json").read_text())["data"]
    if summary["scenario"] != "full-accounting-v1" or Path(summary["data_root"]).resolve() != home / "data":
        raise ValueError("Expected a generated full-accounting regtest demo.")
    events = (summary.get("stress") or {}).get("expense_events") or []
    if not events:
        raise ValueError("The demo summary records no expense payments; rebuild the demo book.")
    scenario = json.loads(SCENARIO.read_text())
    schedule = {row["id"]: row for row in scenario["stress"]["business_expenses"]["schedule"]}
    scope = ["--workspace", scenario["workspace"], "--profile", scenario["profile"]["label"]]

    def cli(*args: str) -> dict:
        result = cli_runner.run(
            ["--data-root", str(home / "data"), "--machine", *args, *scope],
            capture_output=True, text=True,
        )
        if result.returncode:
            raise RuntimeError(f"Expense document seed command failed: {result.stdout or result.stderr}")
        return json.loads(result.stdout)["data"]

    with sqlite3.connect(f"file:{home / 'data/kassiber.sqlite3'}?mode=ro", uri=True) as conn:
        lookup = {
            (row[0], row[1]): row[2]
            for row in conn.execute(
                "SELECT t.external_id, w.label, t.id FROM transactions t JOIN wallets w ON w.id = t.wallet_id "
                "WHERE t.direction = 'outbound'"
            )
        }
        existing_tags = {row[0] for row in conn.execute("SELECT code FROM tags")}
    for expense_id, (label, _prefix) in CATEGORY.items():
        code = expense_id.replace("_", "-")
        if code not in existing_tags:
            cli("metadata", "tags", "create", "--code", code, "--label", label)

    numbers: dict[tuple[str, int], int] = {}
    seeded = []
    with tempfile.TemporaryDirectory(prefix="kassiber-expense-docs-") as scratch:
        for event in sorted(events, key=lambda row: row["paid_at"]):
            expense = schedule[event["expense"]]
            transaction = lookup.get((event["txid"], event["wallet"]))
            if transaction is None:
                raise ValueError(f"No synced payment for {event['key']} ({event['txid']}) in {event['wallet']}")
            paid = datetime.fromisoformat(event["paid_at"].replace("Z", "+00:00")).astimezone(timezone.utc)
            issued = paid - timedelta(days=3 + int(event["txid"][:2], 16) % 9)
            label, prefix = CATEGORY[event["expense"]]
            year = int(event["period"][:4])
            sequence = numbers[(prefix, year)] = numbers.get((prefix, year), 0) + 1
            number = f"{prefix}-{year}-{sequence:04d}"
            pdf, title = document(expense, event, number, issued, paid)
            path = Path(scratch) / f"{number}.pdf"
            path.write_bytes(pdf)
            party = expense["vendor"].split(": ", 1)[-1]
            month = datetime.strptime(event["period"], "%Y-%m").strftime("%B %Y")
            if event["expense"] == "tax_prep":
                month = "Q" + _pdf_quarter(event["period"])
            cli("attachments", "add", "--transaction", transaction, "--file", str(path),
                "--label", f"{title} · {party}", "--media-type", "application/pdf")
            cli("metadata", "notes", "set", "--transaction", transaction,
                "--note", f"{label} {month} · {party} · {number}")
            cli("metadata", "tags", "add", "--transaction", transaction, "--tag", event["expense"].replace("_", "-"))
            seeded.append({"transaction": transaction, "number": number, "expense": event["expense"]})

    result = {"synthetic": True, "documents": len(seeded), "first": seeded[0], "last": seeded[-1]}
    temporary = None
    try:
        with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8", dir=home, prefix=".expense-docs-", delete=False) as handle:
            temporary = Path(handle.name)
            handle.write(json.dumps(result, indent=2) + "\n")
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temporary, receipt_path)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)
    return result


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--demo-home", type=Path, required=True)
    args = parser.parse_args()
    print(json.dumps(seed(args.demo_home.expanduser()), indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
