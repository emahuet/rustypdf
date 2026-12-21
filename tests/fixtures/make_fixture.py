"""Writes deux-pages.pdf: a portrait A4 then a landscape A4, with known words (for the tests).
Page 2 has two link annotations (back to page 1, and a web address) and a web address in plain text.
The document has an outline: the two pages, the second one with a child."""
import sys

def utf16(s):
    return "<" + ("\ufeff" + s).encode("utf-16-be").hex().upper() + ">"

def stream(lines):
    body = "".join(f"BT /F1 {size} Tf {x} {y} Td ({text}) Tj ET\n" for x, y, size, text in lines)
    return f"<< /Length {len(body)} >>\nstream\n{body}endstream"

objects = [
    "<< /Type /Catalog /Pages 2 0 R /Outlines 10 0 R >>",
    "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 7 0 R >> >> /Contents 5 0 R >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 842 595] /Resources << /Font << /F1 7 0 R >> >> /Contents 6 0 R /Annots [8 0 R 9 0 R] >>",
    stream([(72, 760, 24, "Bonjour rustyPDF"), (72, 700, 14, "Page une")]),
    stream([
        (72, 500, 24, "Bonjour encore"),
        (72, 450, 14, "et bonjour pour finir"),
        (72, 400, 14, "Retour au debut"),
        (72, 360, 14, "Le site rustypdf"),
        (72, 320, 14, "Voir www.example.org/doc."),
    ]),
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    # back to page 1, its top 100 points below the top edge
    "<< /Type /Annot /Subtype /Link /Rect [70 395 200 415] /Border [0 0 0] /Dest [3 0 R /XYZ 0 742 0] >>",
    "<< /Type /Annot /Subtype /Link /Rect [70 355 200 375] /Border [0 0 0] /A << /S /URI /URI (https://example.com/rustypdf) >> >>",
    # the outline: two pages, the second one with a child
    "<< /Type /Outlines /First 11 0 R /Last 12 0 R /Count 3 >>",
    f"<< /Title {utf16('Première page')} /Parent 10 0 R /Next 12 0 R /Dest [3 0 R /XYZ 0 842 0] >>",
    f"<< /Title {utf16('Deuxième page')} /Parent 10 0 R /Prev 11 0 R /First 13 0 R /Last 13 0 R /Count 1 /Dest [4 0 R /XYZ 0 595 0] >>",
    "<< /Title (Les liens) /Parent 12 0 R /Dest [4 0 R /XYZ 0 420 0] >>",
]

out = bytearray(b"%PDF-1.4\n")
offsets = []
for i, obj in enumerate(objects, 1):
    offsets.append(len(out))
    out += f"{i} 0 obj\n{obj}\nendobj\n".encode("latin-1")
xref = len(out)
out += f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n".encode()
for o in offsets:
    out += f"{o:010d} 00000 n \n".encode()
out += f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
open(sys.argv[1], "wb").write(out)
