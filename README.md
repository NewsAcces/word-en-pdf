# Word en PDF

Convertit plusieurs fichiers Word en PDF : un seul PDF qui les réunit dans l'ordre que tu
choisis, ou un PDF par fichier. Pour Windows et Mac. Tout se passe sur ton ordinateur : aucun
fichier n'est envoyé.

![L'application avec des fichiers prêts à être convertis](docs/apercu.png)

Il faut **Microsoft Word** ou [LibreOffice](https://fr.libreoffice.org) (gratuit) sur
l'ordinateur : c'est lui qui crée les PDF, pour qu'ils soient identiques à tes documents.

## Télécharger

Prends le fichier de ton système dans la page [Releases](https://github.com/NewsAcces/word-en-pdf/releases/latest) :

- **Windows** : `Word-en-PDF-Windows.exe`, à ouvrir directement.
- **Mac** (Intel et Apple Silicon, macOS 11 ou plus) : `Word-en-PDF-Mac.zip`, à décompresser.

L'application n'est pas signée, ton système affiche donc un avertissement au premier lancement :

- **Windows** : « Informations complémentaires », puis « Exécuter quand même ».
- **Mac** : après un premier essai, « Réglages Système » > « Confidentialité et sécurité » >
  « Ouvrir quand même ». Accepte ensuite que l'application contrôle Word.

## Utiliser

1. Glisse tes fichiers dans la fenêtre (`.docx`, `.docm`, `.doc`, `.rtf` ou `.odt`).
2. Mets-les dans l'ordre en faisant glisser les cartes, ou avec les flèches.
3. Laisse « Réunir en un seul PDF » activé, ou désactive-le pour avoir un PDF par fichier.
4. Clique sur **Convertir en PDF** et choisis où enregistrer.

Les fichiers d'origine ne sont jamais modifiés. Dans un PDF réuni, chaque fichier garde sa mise
en page et sa numérotation, et un signet à son nom permet d'y aller directement. En mode un PDF
par fichier, un PDF déjà présent n'est jamais remplacé : le nouveau s'appelle « Nom (2).pdf ».

Les fichiers protégés par mot de passe doivent d'abord être déprotégés dans Word.

| Raccourci | Action |
| --- | --- |
| Ctrl/Cmd + O | Ajouter des fichiers |
| Ctrl/Cmd + Z | Annuler un retrait |
| Alt + flèche haut ou bas | Déplacer le fichier sélectionné |
| Suppr | Retirer le fichier sélectionné |

En ligne de commande :

```sh
word-en-pdf --pdf sortie.pdf a.docx b.docx
word-en-pdf --separes dossier a.docx b.docx
```

## Compiler

Il faut [Rust](https://rustup.rs), avec les outils C++ de Visual Studio sous Windows.

```sh
cargo test
cargo test -- --ignored   # conversions réelles, avec Word ou LibreOffice
cargo build --release
```

Sur Mac, `bash creer_app_mac.sh` crée `dist/Word en PDF.app`.

| Fichier | Rôle |
| --- | --- |
| `src/ui.rs` | L'interface |
| `src/pdf.rs` | La réunion et l'enregistrement des PDF |
| `src/word.rs` | La lecture des fichiers et le choix entre Word et LibreOffice |
| `src/com.rs` | Le pilotage de Word sous Windows |

Pousser une étiquette `v…` fabrique les deux applications et les publie dans les Releases.
