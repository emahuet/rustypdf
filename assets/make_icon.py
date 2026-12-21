"""Draws the two rustyPDF icons, without background.
App: two sheets (tabs), "PDF" in blue on the front one.
Files: a sheet with a rust band reading "PDF".
Writes rustypdf.ico + rustypdf.png (app, 256 px for the window) and rustypdf-file.ico."""
import sys
from PIL import Image, ImageDraw, ImageFont

S = 1024
BOLD = "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf"
BLUE, BLUE_L = (0x00, 0x5F, 0xB8), (0xB9, 0xDD, 0xFF)
RUST, INK, FOLD_GREY = (0xC2, 0x4E, 0x14), (0x2B, 0x2F, 0x36), (0xE6, 0xE6, 0xE6)
WHITE = (255, 255, 255)
SIZES = [(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)]


def text_center(d, cx, cy, txt, size, fill, w_max=None):
    f = ImageFont.truetype(BOLD, size)
    while w_max and d.textlength(txt, font=f) > w_max:
        size -= 8
        f = ImageFont.truetype(BOLD, size)
    d.text((cx, cy), txt, font=f, fill=fill, anchor="mm")


def page(d, x0, y0, x1, y1, fold, line, lw, fold_fill):
    p = [(x0, y0), (x1 - fold, y0), (x1, y0 + fold), (x1, y1), (x0, y1)]
    d.polygon(p, fill=WHITE)
    d.line(p + [p[0]], fill=line, width=lw, joint="curve")
    corner = [(x1 - fold, y0), (x1 - fold, y0 + fold), (x1, y0 + fold)]
    d.polygon(corner, fill=fold_fill)
    d.line(corner, fill=line, width=lw, joint="curve")


def app(d):
    d.rectangle([120, 60, 700, 830], fill=BLUE_L, outline=BLUE, width=36)
    page(d, 300, 190, 900, 970, 200, BLUE, 40, BLUE_L)
    text_center(d, 600, 640, "PDF", 230, BLUE, w_max=500)


def pdf_file(d):
    page(d, 190, 70, 834, 954, 220, INK, 40, FOLD_GREY)
    d.rounded_rectangle([110, 470, 760, 760], radius=40, fill=RUST)
    text_center(d, 435, 615, "PDF", 250, WHITE)


def draw(fn):
    im = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    fn(ImageDraw.Draw(im))
    return im


out = sys.argv[1]
a = draw(app)
a.resize((256, 256), Image.LANCZOS).save(f"{out}/rustypdf.png")
a.save(f"{out}/rustypdf.ico", sizes=SIZES)
draw(pdf_file).save(f"{out}/rustypdf-file.ico", sizes=SIZES)
