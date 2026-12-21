"""Writes protege-aes256.pdf and protege-rc4.pdf: deux-pages.pdf behind the password "été 2026"
(needs pypdf and cryptography). Usage: make_protege.py deux-pages.pdf <output folder>"""
import sys
from pathlib import Path

from pypdf import PdfWriter

source, out = Path(sys.argv[1]), Path(sys.argv[2])
# the PDF standard: UTF-8 with AES-256, Latin-1 before
for name, algorithm, encoding in [("aes256", "AES-256", "utf-8"), ("rc4", "RC4-128", "latin-1")]:
    w = PdfWriter(clone_from=source)
    w.encrypt("été 2026".encode(encoding), algorithm=algorithm)
    w.write(out / f"protege-{name}.pdf")
