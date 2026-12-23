# rustyPDF

[English](README.md)

Un lecteur PDF pour Windows, avec des onglets et rien d'autre : pas de compte, pas d'annotations, pas de cloud. Je l'ai écrit parce que mon navigateur était rempli d'onglets de PDF.

![Lecture d'un livre, avec son sommaire à côté](docs/reading.png)

## Ce qu'il fait

- **Des onglets dans une seule fenêtre.** Un PDF ouvert depuis l'Explorateur arrive dans un nouvel onglet de la fenêtre déjà ouverte.
- **Deux PDF côte à côte.** Clic droit sur un onglet, « Afficher à côté ». Chacun garde sa page et son zoom.
- **La lecture reprend où elle s'était arrêtée.** Un PDF se rouvre à la page où tu l'avais fermé.
- **Sommaire et miniatures** dans un panneau latéral. Certains PDF mettent tous leurs titres au même niveau : quand ils sont numérotés, ou disent « Chapitre 2 », rustyPDF retrouve les niveaux.
- **Recherche** dans tout le document, **impression**, liens cliquables.
- **Sélection du texte** : double-clic pour un mot, triple-clic pour un paragraphe. La copie se fait en texte simple, ou en Markdown avec les titres, le gras et les listes.
- **Double page** comme un livre ouvert, **rotation**, zoom sur la page ou sur sa largeur.
- **PDF protégés par mot de passe.** Il est demandé à chaque ouverture et n'est jamais enregistré.
- Thème clair ou sombre, selon Windows. L'interface est en français quand Windows l'est, en anglais sinon.

![Deux livres côte à côte, thème sombre](docs/side-by-side.png)

## Installer

1. Télécharge `rustypdf-windows-x64.zip` depuis les [versions publiées](../../releases).
2. Décompresse-le dans le dossier de ton choix et garde `rustypdf.exe` et `pdfium.dll` ensemble.
3. Lance `rustypdf.exe`.

L'exécutable n'est pas signé : SmartScreen affiche un avertissement la première fois (Informations complémentaires, puis Exécuter quand même).

Pour ouvrir tes PDF avec, clique sur « Définir comme lecteur PDF par défaut » en bas de la fenêtre. Windows ouvre sa page de réglages, où tu confirmes.

Pour le retirer, lance `rustypdf.exe --unregister`, puis supprime son dossier, `%LOCALAPPDATA%\rustypdf` et `%APPDATA%\rustypdf`.

## Raccourcis

| Touches | Action |
|---|---|
| Ctrl+O | ouvrir un PDF |
| Ctrl+W, clic molette sur un onglet | fermer l'onglet |
| Ctrl+Tab, Ctrl+Maj+Tab | onglet suivant, précédent |
| Ctrl+F, puis Entrée ou F3 | chercher, résultat suivant (avec Maj : précédent) |
| Ctrl+P | imprimer |
| F5 | recharger le PDF (rustyPDF le propose aussi quand le fichier a changé) |
| Ctrl+molette, Ctrl++ et Ctrl+- | zoomer |
| Ctrl+0 | taille réelle |
| Gauche, Droite | page précédente, suivante |
| Début | revenir au début |
| Ctrl+D, Ctrl+Maj+D | double page, décaler d'une page |
| Ctrl+R, Ctrl+Maj+R | pivoter à droite, à gauche (le fichier n'est pas modifié) |
| Ctrl+C, Ctrl+Maj+C | copier en texte, en Markdown |
| Ctrl+A | tout sélectionner |
| F11 | plein écran |

Après un clic dans le panneau latéral, Haut et Bas passent d'une page à l'autre ou d'un titre à l'autre.

## Ce qu'il écrit sur ton PC

- `%LOCALAPPDATA%\rustypdf\positions.txt` : les 500 derniers PDF ouverts, avec la page où tu en étais.
- `%APPDATA%\rustypdf\data\app.ron` : la taille et la place de la fenêtre, si le panneau latéral est ouvert, et l'état de l'interface.
- Ton propre registre (`HKEY_CURRENT_USER`), au premier lancement, puis seulement si quelque chose change (son emplacement, la langue) : ce qu'il faut à Windows pour proposer rustyPDF parmi les lecteurs PDF. `--unregister` l'enlève.
- Il ne se connecte à rien sur internet et n'ouvre aucun port réseau. Un deuxième PDF rejoint la fenêtre ouverte par un canal interne à Windows (« named pipe »), où seuls ton compte, les administrateurs et Windows lui-même peuvent écrire.

## Compiler

Rust 2024, [egui](https://github.com/emilk/egui) pour la fenêtre et [Pdfium](https://pdfium.googlesource.com/pdfium/), le moteur de Chrome, pour les PDF. La compilation se fait depuis Linux ou WSL avec mingw :

```bash
sudo apt install gcc-mingw-w64-x86-64
rustup target add x86_64-pc-windows-gnu
scripts/fetch_pdfium.sh   # Pdfium, version fixée, dans vendor/pdfium/
cargo build --release     # target/x86_64-pc-windows-gnu/release/rustypdf.exe
```

L'exe a besoin de `pdfium.dll` à côté de lui. Depuis WSL, `./deploy.sh` compile et installe les deux dans `%LOCALAPPDATA%\rustypdf`.

`cargo test` lance le programme de test Windows : par l'interop depuis WSL, avec Wine dans la CI (voir `.github/workflows/ci.yml`). Les tests lisent de vrais PDF avec le vrai Pdfium. `rustypdf.exe --screenshot out.png fichier.pdf` enregistre une image de la fenêtre, et les autres options de test sont en haut de `src/main.rs`.

## Crédits

L'apparence vient de [rustyfiles](https://github.com/gelenmedya/rustyfiles), un explorateur de fichiers pour Windows (MIT). Les Pdfium compilés viennent de [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries). Les livres des images viennent du [Projet Gutenberg](https://www.gutenberg.org/).

## Licence

[MIT](LICENSE). La version publiée contient Pdfium et des bibliothèques Rust sous leurs propres licences, reprises dans `THIRD-PARTY-LICENSES.txt`.
