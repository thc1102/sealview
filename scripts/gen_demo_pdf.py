#!/usr/bin/env python3
"""Generate a small multi-page demo PDF without third-party dependencies."""
from pathlib import Path


def pdf_escape(text: str) -> str:
    return text.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")


def text(x, y, size, value, font="F2", color="0.06 0.09 0.16"):
    return f"BT {color} rg /{font} {size} Tf 1 0 0 1 {x} {y} Tm ({pdf_escape(value)}) Tj ET\n"


def rect(x, y, w, h, color, radius=0):
    return f"{color} rg {x} {y} {w} {h} re f\n"


def page_one():
    c = []
    c.append(rect(0, 0, 595, 842, "1 1 1"))
    c.append(rect(0, 770, 595, 72, "0.055 0.125 0.27"))
    c.append(rect(0, 766, 595, 4, "0.20 0.79 0.72"))
    c.append(text(42, 800, 13, "SEALVIEW / RUNTIME DOCUMENT", "F1", "0.75 0.86 1"))
    c.append(text(42, 650, 38, "Confidential", "F2", "0.06 0.09 0.16"))
    c.append(text(42, 606, 38, "briefing", "F2", "0.06 0.09 0.16"))
    c.append(rect(42, 566, 150, 5, "0.20 0.39 1"))
    c.append(text(42, 518, 14, "This PDF is rendered from an encrypted .svw container.", "F1", "0.28 0.34 0.44"))
    c.append(rect(42, 240, 511, 220, "0.93 0.96 1"))
    c.append(rect(42, 240, 8, 220, "0.20 0.39 1"))
    c.append(text(72, 414, 16, "Core promise", "F2", "0.06 0.09 0.16"))
    for i, line in enumerate([
        "The file is encrypted with the recipient's public key.",
        "The plaintext is produced only while SealView is open.",
        "No temporary viewer file is written to the filesystem.",
    ]):
        c.append(text(72, 376 - i * 28, 12, line, "F1", "0.22 0.28 0.38"))
    c.append(rect(42, 86, 511, 110, "0.055 0.125 0.27"))
    c.append(text(64, 150, 11, "RECIPIENT-BOUND", "F1", "0.55 0.82 0.77"))
    c.append(text(64, 114, 19, "Only the matching private key can open this file.", "F2", "1 1 1"))
    c.append(text(42, 52, 9, "SealView demo asset  ·  page 1 of 3", "F1", "0.45 0.5 0.58"))
    return "".join(c)


def page_two():
    c = []
    c.append(rect(0, 0, 595, 842, "1 1 1"))
    c.append(rect(0, 770, 595, 72, "0.055 0.125 0.27"))
    c.append(rect(0, 766, 595, 4, "0.20 0.79 0.72"))
    c.append(text(42, 800, 13, "SEALVIEW / HOW IT WORKS", "F1", "0.75 0.86 1"))
    c.append(text(42, 686, 30, "What the container hides", "F2", "0.06 0.09 0.16"))
    c.append(text(42, 652, 13, "Metadata is encrypted inside the authenticated manifest.", "F1", "0.28 0.34 0.44"))
    rows = [
        ("01", "Original file name", "Encrypted in the manifest"),
        ("02", "MIME type and size", "Encrypted in the manifest"),
        ("03", "File contents", "Chunked AES-256-GCM"),
        ("04", "Recipient slots", "X25519 HPKE key encapsulation"),
    ]
    y = 560
    for number, title, body in rows:
        c.append(rect(42, y, 511, 62, "0.96 0.97 0.99"))
        c.append(text(58, y + 34, 15, number, "F2", "0.20 0.39 1"))
        c.append(text(100, y + 35, 13, title, "F2", "0.06 0.09 0.16"))
        c.append(text(100, y + 16, 10, body, "F1", "0.40 0.45 0.53"))
        y -= 76
    c.append(
        text(
            42,
            104,
            11,
            "Tampering with the header, manifest, or any ciphertext chunk fails authentication.",
            "F1",
            "0.30 0.36 0.46",
        )
    )
    c.append(text(42, 52, 9, "SealView demo asset  ·  page 2 of 3", "F1", "0.45 0.5 0.58"))
    return "".join(c)


def page_three():
    c = []
    c.append(rect(0, 0, 595, 842, "1 1 1"))
    c.append(rect(0, 770, 595, 72, "0.055 0.125 0.27"))
    c.append(rect(0, 766, 595, 4, "0.20 0.79 0.72"))
    c.append(text(42, 800, 13, "SEALVIEW / VERIFICATION", "F1", "0.75 0.86 1"))
    c.append(rect(42, 552, 511, 190, "0.055 0.125 0.27"))
    c.append(text(70, 684, 13, "CHUNKED AUTHENTICATED ENCRYPTION", "F1", "0.55 0.82 0.77"))
    c.append(text(70, 632, 30, "Decrypt. Render. Forget.", "F2", "1 1 1"))
    c.append(text(70, 592, 12, "The plaintext never leaves process memory on Linux.", "F1", "0.75 0.86 1"))
    c.append(text(42, 480, 15, "Verified properties", "F2", "0.06 0.09 0.16"))
    checks = [
        "Header and manifest are bound by a keyed MAC.",
        "Each 256 KiB chunk is independently authenticated.",
        "The final file length is checked against the manifest.",
        "A missing, reordered, or truncated chunk is rejected.",
        "Locking clears the private key and document session.",
    ]
    for i, line in enumerate(checks):
        c.append(rect(42, 438 - i * 34, 8, 8, "0.20 0.79 0.72"))
        c.append(text(64, 437 - i * 34, 12, line, "F1", "0.22 0.28 0.38"))
    c.append(rect(42, 138, 511, 86, "0.98 0.95 0.87"))
    c.append(text(60, 190, 10, "REMINDER", "F2", "0.55 0.37 0.02"))
    c.append(text(60, 166, 11, "Client-side protection cannot stop screenshots or memory forensics.", "F1", "0.36 0.28 0.12"))
    c.append(text(42, 52, 9, "SealView demo asset  ·  page 3 of 3", "F1", "0.45 0.5 0.58"))
    return "".join(c)


def build():
    pages = [page_one(), page_two(), page_three()]
    objects = []

    def add(obj: bytes):
        objects.append(obj)
        return len(objects)

    catalog_id = add(b"")
    pages_id = add(b"")
    fonts = [
        add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"),
        add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>"),
    ]
    page_ids = []
    for content in pages:
        data = content.encode("latin-1")
        content_id = add(b"<< /Length " + str(len(data)).encode() + b" >>\nstream\n" + data + b"\nendstream")
        page_id = add(
            f"<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 595 842] "
            f"/Resources << /Font << /F1 {fonts[0]} 0 R /F2 {fonts[1]} 0 R >> >> "
            f"/Contents {content_id} 0 R >>".encode()
        )
        page_ids.append(page_id)

    objects[catalog_id - 1] = f"<< /Type /Catalog /Pages {pages_id} 0 R >>".encode()
    kids = " ".join(f"{pid} 0 R" for pid in page_ids)
    objects[pages_id - 1] = f"<< /Type /Pages /Kids [{kids}] /Count {len(page_ids)} >>".encode()

    out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = [0]
    for index, obj in enumerate(objects, 1):
        offsets.append(len(out))
        out += f"{index} 0 obj\n".encode() + obj + b"\nendobj\n"
    xref = len(out)
    out += f"xref\n0 {len(objects) + 1}\n".encode()
    out += b"0000000000 65535 f \n"
    for offset in offsets[1:]:
        out += f"{offset:010d} 00000 n \n".encode()
    out += (
        f"trailer\n<< /Size {len(objects) + 1} /Root {catalog_id} 0 R >>\n"
        f"startxref\n{xref}\n%%EOF\n"
    ).encode()
    return bytes(out)


if __name__ == "__main__":
    target = Path(__file__).resolve().parent.parent / "demo" / "samples" / "security-briefing.pdf"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_bytes(build())
    print(f"wrote {target} ({target.stat().st_size} bytes)")
