//! La lecture des fichiers Word et leur conversion, par Word ou à défaut par LibreOffice.

use std::fs;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const EXTENSIONS: [&str; 5] = ["docx", "docm", "doc", "rtf", "odt"];

type Res<T> = Result<T, String>;

pub fn accepte(chemin: &Path) -> bool {
    chemin.extension().is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Taille du fichier, et nombre de pages noté par Word au dernier enregistrement.
pub fn examiner(chemin: &Path) -> Res<(u64, Option<u32>)> {
    let mut f = fs::File::open(chemin).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "Fichier introuvable : a-t-il été déplacé ?",
        _ => "Fichier bloqué : ferme-le dans Word puis réessaie",
    })?;
    let octets = f.metadata().map_or(0, |m| m.len());
    if octets == 0 {
        return Err("Fichier vide".into());
    }
    let moderne = chemin
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("docx") || e.eq_ignore_ascii_case("docm"));
    if !moderne {
        return Ok((octets, None));
    }
    let mut magie = [0u8; 4];
    let lu = f.read(&mut magie).unwrap_or(0);
    f.rewind().map_err(|e| e.to_string())?;
    if lu == 4 && magie == [0xD0, 0xCF, 0x11, 0xE0] {
        return Err("Fichier protégé par mot de passe".into());
    }
    let pages = pages(std::io::BufReader::new(f)).ok_or("Fichier abîmé ou illisible")?;
    Ok((octets, pages))
}

/// Rien si ce n'est pas un document ; `Some(None)` si le nombre de pages n'est pas noté.
fn pages(source: impl Read + Seek) -> Option<Option<u32>> {
    let mut zip = zip::ZipArchive::new(source).ok()?;
    zip.by_name("[Content_Types].xml").ok()?;
    let mut t = String::new();
    let lu = zip
        .by_name("docProps/app.xml")
        .is_ok_and(|f| f.take(1 << 20).read_to_string(&mut t).is_ok());
    let lire = || {
        let doc = roxmltree::Document::parse(t.trim_start_matches('\u{feff}')).ok()?;
        let n = doc.descendants().find(|n| n.tag_name().name() == "Pages")?;
        n.text()?.trim().parse().ok().filter(|p| *p > 0)
    };
    Some(if lu { lire() } else { None })
}

pub enum Moteur {
    #[cfg(windows)]
    Word(crate::com::Word),
    #[cfg(target_os = "macos")]
    Word,
    Libre(PathBuf),
}

impl Moteur {
    pub fn trouver() -> Res<Moteur> {
        #[cfg(windows)]
        if let Some(w) = crate::com::Word::demarrer() {
            return Ok(Moteur::Word(w));
        }
        #[cfg(target_os = "macos")]
        if Path::new("/Applications/Microsoft Word.app").exists() {
            return Ok(Moteur::Word);
        }
        libreoffice().map(Moteur::Libre).ok_or_else(|| {
            "Il faut Microsoft Word ou LibreOffice (gratuit) sur cet ordinateur pour créer des PDF."
                .into()
        })
    }

    /// `balises` garde la structure utilisée par les lecteurs d'écran.
    #[cfg_attr(not(windows), allow(unused_variables))]
    pub fn convertir(&self, source: &Path, dossier: &Path, balises: bool) -> Res<PathBuf> {
        fs::create_dir_all(dossier).map_err(|e| e.to_string())?;
        let pdf = dossier.join("document.pdf");
        match self {
            #[cfg(windows)]
            Moteur::Word(w) => w.convertir(source, &pdf, balises)?,
            #[cfg(target_os = "macos")]
            Moteur::Word => word_mac(source, &pdf)?,
            Moteur::Libre(soffice) => libre(soffice, source, dossier, &pdf)?,
        }
        if !pdf.exists() {
            return Err("La conversion n'a rien produit".into());
        }
        Ok(pdf)
    }
}

/// Où préparer les PDF. Sur Mac, Word n'écrit sans demander que dans son propre dossier.
pub fn dossier_temporaire() -> PathBuf {
    #[cfg(target_os = "macos")]
    if let Some(h) = std::env::var_os("HOME") {
        let d = PathBuf::from(h).join("Library/Group Containers/UBF8T346G9.Office");
        if d.is_dir() {
            return d;
        }
    }
    std::env::temp_dir()
}

fn libreoffice() -> Option<PathBuf> {
    let mut lieux: Vec<PathBuf> =
        vec!["/Applications/LibreOffice.app/Contents/MacOS/soffice".into()];
    for v in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(d) = std::env::var_os(v) {
            lieux.push(PathBuf::from(d).join("LibreOffice\\program\\soffice.exe"));
        }
    }
    lieux.into_iter().find(|p| p.is_file())
}

fn libre(soffice: &Path, source: &Path, dossier: &Path, pdf: &Path) -> Res<()> {
    // Un profil à part : la conversion marche même si LibreOffice est déjà ouvert.
    let profil = dossier.with_file_name("profil").to_string_lossy().replace('\\', "/");
    let profil = format!("file:///{}", profil.trim_start_matches('/').replace(' ', "%20"));
    let mut c = Command::new(soffice);
    c.arg(format!("-env:UserInstallation={profil}"))
        .args(["--headless", "--norestore", "--convert-to", "pdf", "--outdir"])
        .arg(dossier)
        .arg(std::path::absolute(source).map_err(|e| e.to_string())?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // sans console
    }
    c.output().map_err(|e| format!("LibreOffice ne démarre pas ({e})"))?;
    let mut nom = source.file_stem().unwrap_or_default().to_os_string();
    nom.push(".pdf");
    fs::rename(dossier.join(nom), pdf)
        .map_err(|_| "LibreOffice n'a pas pu convertir ce fichier".to_string())
}

#[cfg(target_os = "macos")]
fn word_mac(source: &Path, pdf: &Path) -> Res<()> {
    const SCRIPT: &str = r#"on run {source, sortie}
    tell application "Microsoft Word"
        open (POSIX file source)
        set d to active document
        save as d file name sortie file format format PDF
        close d saving no
    end tell
end run"#;
    let source = std::path::absolute(source).map_err(|e| e.to_string())?;
    let r = Command::new("osascript")
        .args(["-e", SCRIPT])
        .arg(source)
        .arg(pdf)
        .output()
        .map_err(|e| e.to_string())?;
    if r.status.success() {
        return Ok(());
    }
    let detail = String::from_utf8_lossy(&r.stderr);
    Err(format!("Word n'a pas pu convertir ce fichier. {}", detail.trim()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    /// Construit un .docx minimal, une page par texte.
    pub fn docx(dossier: &Path, nom: &str, pages: &[&str]) -> PathBuf {
        let corps: Vec<String> =
            pages.iter().map(|t| format!("<w:p><w:r><w:t>{t}</w:t></w:r></w:p>")).collect();
        let corps = corps.join("<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>");
        let chemin = dossier.join(nom);
        let mut z = zip::ZipWriter::new(fs::File::create(&chemin).unwrap());
        let o = zip::write::SimpleFileOptions::default();
        for (n, c) in [
            ("[Content_Types].xml", "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></Types>".to_string()),
            ("_rels/.rels", "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"a\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/></Relationships>".into()),
            ("docProps/app.xml", format!("<Properties><Pages>{}</Pages></Properties>", pages.len())),
            ("word/document.xml", format!("<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>{corps}</w:body></w:document>")),
        ] {
            z.start_file(n, o).unwrap();
            z.write_all(c.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        chemin
    }

    pub fn dossier(nom: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("word-en-pdf-test-{}-{nom}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn examine_les_fichiers() {
        let d = dossier("examen");
        assert_eq!(examiner(&docx(&d, "a.docx", &["un", "deux"])).unwrap().1, Some(2));
        for (nom, octets, attendu) in [
            ("vide.docx", &b""[..], "vide"),
            ("faux.docx", b"bonjour", "abîmé"),
            ("secret.docx", b"\xD0\xCF\x11\xE0....", "mot de passe"),
        ] {
            fs::write(d.join(nom), octets).unwrap();
            assert!(examiner(&d.join(nom)).unwrap_err().contains(attendu), "{nom}");
        }
        fs::write(d.join("ancien.doc"), b"\xD0\xCF\x11\xE0....").unwrap();
        assert_eq!(examiner(&d.join("ancien.doc")).unwrap().1, None);
        assert!(examiner(&d.join("absent.docx")).unwrap_err().contains("introuvable"));
        assert!(accepte(Path::new("A.DOCX")) && !accepte(Path::new("a.pdf")));
        fs::remove_dir_all(d).unwrap();
    }
}
