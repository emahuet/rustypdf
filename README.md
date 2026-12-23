# rustyPDF

[Français](README.fr.md)

A PDF reader for Windows with tabs, and nothing else: no account, no annotations, no cloud. I wrote it because my browser was full of PDF tabs.

![Reading a book, with its contents on the side](docs/reading.png)

## What it does

- **Tabs in one window.** A PDF opened from Explorer goes to a new tab of the window already open.
- **Two PDFs side by side.** Right-click a tab, "Show side by side". Each keeps its own page and zoom.
- **Picks up where you left off.** A PDF opens again at the page where you closed it.
- **Contents and thumbnails** in a side panel. Some PDFs put every heading on the same level: when the titles are numbered, or say "Chapter 2", rustyPDF puts the levels back.
- **Search** in the whole document, **printing**, clickable links.
- **Text selection**: double-click a word, triple-click a paragraph. Copy as plain text, or as Markdown with headings, bold and lists.
- **Two pages** like an open book, **rotation**, zoom to the page or to its width.
- **Password-protected PDFs.** The password is asked each time and never saved.
- Light and dark themes, following Windows. The interface is in English, or in French when Windows is.

![Two books side by side, dark theme](docs/side-by-side.png)

## Install

1. Download `rustypdf-windows-x64.zip` from the [releases](../../releases).
2. Extract it to a folder of your choice and keep `rustypdf.exe` and `pdfium.dll` together.
3. Run `rustypdf.exe`.

The executable is not signed, so SmartScreen shows a warning the first time (More info, then Run anyway).

To open PDFs with it, click "Set as default PDF reader" at the bottom of the window. Windows opens its settings page, and you confirm there.

To remove it, run `rustypdf.exe --unregister`, then delete its folder, `%LOCALAPPDATA%\rustypdf` and `%APPDATA%\rustypdf`.

## Shortcuts

| Keys | Action |
|---|---|
| Ctrl+O | open a PDF |
| Ctrl+W, middle click on a tab | close the tab |
| Ctrl+Tab, Ctrl+Shift+Tab | next, previous tab |
| Ctrl+F, then Enter or F3 | search, next result (with Shift: previous) |
| Ctrl+P | print |
| F5 | reload the PDF (rustyPDF also asks when the file has changed) |
| Ctrl+wheel, Ctrl++ and Ctrl+- | zoom |
| Ctrl+0 | actual size |
| Left, Right | previous, next page |
| Home | back to the beginning |
| Ctrl+D, Ctrl+Shift+D | two pages, shift them by one |
| Ctrl+R, Ctrl+Shift+R | rotate right, left (the file is not changed) |
| Ctrl+C, Ctrl+Shift+C | copy as text, as Markdown |
| Ctrl+A | select all |
| F11 | full screen |

After a click in the side panel, Up and Down go from page to page or from heading to heading.

## What it writes on your PC

- `%LOCALAPPDATA%\rustypdf\positions.txt`: the last 500 PDFs opened, with the page you were on.
- `%APPDATA%\rustypdf\data\app.ron`: the size and place of the window, whether the side panel is open, and the state of the interface.
- Your own registry (`HKEY_CURRENT_USER`), at the first start, then only when something changes (its place, the language): what Windows needs to offer rustyPDF among the PDF readers. `--unregister` takes it back.
- It connects to nothing on the internet and opens no network port. A second PDF joins the open window through a Windows named pipe, which only your account, the administrators and Windows itself can write to.

## Build

Rust 2024, [egui](https://github.com/emilk/egui) for the window and [Pdfium](https://pdfium.googlesource.com/pdfium/), the engine of Chrome, for the PDFs. It cross-compiles from Linux or WSL with mingw:

```bash
sudo apt install gcc-mingw-w64-x86-64
rustup target add x86_64-pc-windows-gnu
scripts/fetch_pdfium.sh   # Pdfium, pinned version, into vendor/pdfium/
cargo build --release     # target/x86_64-pc-windows-gnu/release/rustypdf.exe
```

The exe needs `pdfium.dll` next to it. From WSL, `./deploy.sh` builds and installs both in `%LOCALAPPDATA%\rustypdf`.

`cargo test` runs the Windows test program: through interop from WSL, through Wine in the CI (see `.github/workflows/ci.yml`). The tests read real PDFs with the real Pdfium. `rustypdf.exe --screenshot out.png file.pdf` saves a picture of the window, and the other test options are at the top of `src/main.rs`.

## Credits

The look comes from [rustyfiles](https://github.com/gelenmedya/rustyfiles), a file explorer for Windows (MIT). The Pdfium builds come from [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries). The books in the pictures are from [Project Gutenberg](https://www.gutenberg.org/).

## License

[MIT](LICENSE). The release contains Pdfium and Rust libraries under their own licenses, given in `THIRD-PARTY-LICENSES.txt`.
