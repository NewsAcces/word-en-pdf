//! La production des PDF : un seul pour tous les fichiers, ou un par fichier.

use crate::word::{self, Moteur};
use lopdf::{dictionary, Document, Object, ObjectId, StringFormat};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

type Res<T> = Result<T, String>;

#[derive(Clone, Debug, PartialEq)]
pub enum Sortie {
    /// Tous les fichiers réunis dans ce PDF.
    Unique(PathBuf),
    /// Un PDF par fichier, dans ce dossier.
    Dossier(PathBuf),
}

/// Dossier de travail, supprimé à la fin de la conversion, même en cas d'erreur.
struct Atelier(PathBuf);

impl Drop for Atelier {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn atelier() -> Res<Atelier> {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let nom = format!("word-en-pdf-{}-{}", std::process::id(), t.map_or(0, |t| t.as_nanos()));
    let d = word::dossier_temporaire().join(nom);
    fs::create_dir_all(&d).map_err(|e| format!("Dossier temporaire inaccessible ({e})."))?;
    Ok(Atelier(d))
}

/// Rien n'est écrit dans `sortie` tant que tous les fichiers ne sont pas convertis.
pub fn convertir(
    chemins: &[PathBuf],
    sortie: &Sortie,
    annuler: &AtomicBool,
    mut etape: impl FnMut(usize),
) -> Res<()> {
    if chemins.is_empty() {
        return Err("Ajoute au moins un fichier.".into());
    }
    let continuer = || {
        if annuler.load(Ordering::Relaxed) { Err("Conversion annulée".to_string()) } else { Ok(()) }
    };
    let atelier = atelier()?;
    let moteur = Moteur::trouver()?;
    // La réunion ne garde pas les balises : inutile de les produire.
    let balises = chemins.len() == 1 || matches!(sortie, Sortie::Dossier(_));
    let mut faits = vec![];
    for (i, chemin) in chemins.iter().enumerate() {
        continuer()?;
        let pdf = moteur.convertir(chemin, &atelier.0.join(i.to_string()), balises).map_err(|e| {
            format!("« {} » : {e}", chemin.file_name().unwrap_or_default().to_string_lossy())
        })?;
        faits.push((chemin.file_stem().unwrap_or_default().to_string_lossy().into_owned(), pdf));
        etape(i + 1);
    }
    drop(moteur);
    continuer()?;
    match sortie {
        Sortie::Unique(p) if faits.len() == 1 => placer(&faits[0].1, p),
        Sortie::Unique(p) => {
            let reuni = atelier.0.join("reuni.pdf");
            reunir(&faits, &reuni)?;
            placer(&reuni, p)
        }
        Sortie::Dossier(d) => {
            faits.iter().try_for_each(|(titre, pdf)| placer(pdf, &nom_libre(d, titre)))
        }
    }
}

/// « Rapport.pdf », ou « Rapport (2).pdf » si ce nom est déjà pris.
fn nom_libre(dossier: &Path, titre: &str) -> PathBuf {
    let mut p = dossier.join(format!("{titre}.pdf"));
    let mut n = 2;
    while p.exists() {
        p = dossier.join(format!("{titre} ({n}).pdf"));
        n += 1;
    }
    p
}

/// Écrit d'abord à côté, puis remplace : jamais de fichier à moitié écrit.
fn placer(pdf: &Path, sortie: &Path) -> Res<()> {
    let mut nom = sortie.file_name().unwrap_or_default().to_os_string();
    nom.push(format!(".{}.tmp", std::process::id()));
    let temporaire = sortie.with_file_name(nom);
    fs::copy(pdf, &temporaire).and_then(|_| fs::rename(&temporaire, sortie)).map_err(|_| {
        let _ = fs::remove_file(&temporaire);
        "Impossible d'enregistrer ici. Si le PDF est déjà ouvert, ferme-le puis réessaie.".into()
    })
}

fn texte(t: &str) -> Object {
    let mut v = vec![0xFE, 0xFF];
    v.extend(t.encode_utf16().flat_map(u16::to_be_bytes));
    Object::String(v, StringFormat::Hexadecimal)
}

/// Une propriété de page, éventuellement héritée des nœuds parents.
fn heritee(d: &Document, page: ObjectId, cle: &[u8]) -> Option<Object> {
    let mut id = page;
    for _ in 0..64 {
        let noeud = d.get_dictionary(id).ok()?;
        if let Ok(v) = noeud.get(cle) {
            return Some(v.clone());
        }
        id = noeud.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

/// Met les PDF bout à bout, avec un signet par fichier.
fn reunir(parties: &[(String, PathBuf)], sortie: &Path) -> Res<()> {
    let mut fin = Document::with_version("1.7");
    let racine = fin.new_object_id();
    let plan = fin.new_object_id();
    let mut pages: Vec<Object> = vec![];
    let mut signets: Vec<ObjectId> = vec![];
    for (titre, chemin) in parties {
        let erreur = |e: lopdf::Error| format!("« {titre} » : PDF intermédiaire illisible ({e})");
        let mut d = Document::load(chemin).map_err(erreur)?;
        d.renumber_objects_with(fin.max_id + 1);
        let siennes: Vec<ObjectId> = d.get_pages().into_values().collect();
        let Some(premiere) = siennes.first().copied() else {
            return Err(format!("« {titre} » : aucun contenu à convertir"));
        };
        for id in &siennes {
            let proprietes: Vec<_> = ["Resources", "MediaBox", "CropBox", "Rotate"]
                .into_iter()
                .filter_map(|cle| Some((cle, heritee(&d, *id, cle.as_bytes())?)))
                .collect();
            let page = d.get_object_mut(*id).and_then(Object::as_dict_mut).map_err(erreur)?;
            for (cle, v) in proprietes {
                page.set(cle, v);
            }
            page.set("Parent", racine);
            page.remove(b"StructParents");
            pages.push((*id).into());
        }
        // Le plan du fichier devient le contenu de son signet.
        let ancien = d
            .catalog()
            .ok()
            .and_then(|c| c.get(b"Outlines").ok()?.as_reference().ok())
            .filter(|id| d.get_dictionary(*id).is_ok_and(|o| o.has(b"First")));
        let mut signet = dictionary! {
            "Title" => texte(titre),
            "Parent" => plan,
            "Dest" => vec![premiere.into(), "Fit".into()],
        };
        if let Some(o) = ancien.and_then(|id| d.get_dictionary(id).ok()) {
            for cle in ["First", "Last"] {
                if let Ok(v) = o.get(cle.as_bytes()) {
                    signet.set(cle, v.clone());
                }
            }
            let n = o.get(b"Count").and_then(Object::as_i64).unwrap_or(1).abs().max(1);
            signet.set("Count", -n); // replié
        }
        fin.max_id = d.max_id;
        fin.objects.append(&mut d.objects);
        let id = ancien.unwrap_or_else(|| fin.new_object_id());
        fin.objects.insert(id, signet.into());
        signets.push(id);
    }
    for (i, id) in signets.iter().enumerate() {
        let voisins = [("Prev", i.checked_sub(1)), ("Next", Some(i + 1))];
        let d = fin.get_object_mut(*id).and_then(Object::as_dict_mut).map_err(|e| e.to_string())?;
        for (cle, k) in voisins {
            if let Some(v) = k.and_then(|k| signets.get(k)) {
                d.set(cle, *v);
            }
        }
    }
    let total = pages.len() as i64;
    fin.objects.insert(
        racine,
        dictionary! { "Type" => "Pages", "Kids" => pages, "Count" => total }.into(),
    );
    fin.objects.insert(
        plan,
        dictionary! {
            "Type" => "Outlines",
            "First" => signets[0],
            "Last" => signets[signets.len() - 1],
            "Count" => signets.len() as i64,
        }
        .into(),
    );
    let catalogue = fin.add_object(dictionary! {
        "Type" => "Catalog", "Pages" => racine, "Outlines" => plan, "PageMode" => "UseOutlines",
    });
    let infos = fin.add_object(dictionary! { "Producer" => texte("Word en PDF") });
    fin.trailer.set("Root", catalogue);
    fin.trailer.set("Info", infos);
    fin.prune_objects();
    fin.compress();
    fin.save(sortie).map_err(|e| format!("L'enregistrement a échoué ({e})."))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::word::tests::{docx, dossier};
    use lopdf::content::{Content, Operation};
    use lopdf::Stream;

    /// Un PDF dont les pages héritent leur format et leurs polices du nœud parent.
    fn pdf(chemin: &Path, textes: &[&str], largeur: i64, plan: bool) {
        let mut d = Document::with_version("1.5");
        let racine = d.new_object_id();
        let police = d.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        });
        let mut pages: Vec<Object> = vec![];
        for t in textes {
            let c = Content {
                operations: vec![
                    Operation::new("BT", vec![]),
                    Operation::new("Tf", vec!["F1".into(), 20.into()]),
                    Operation::new("Td", vec![50.into(), 500.into()]),
                    Operation::new("Tj", vec![Object::string_literal(*t)]),
                    Operation::new("ET", vec![]),
                ],
            };
            let c = d.add_object(Stream::new(dictionary! {}, c.encode().unwrap()));
            let page = dictionary! { "Type" => "Page", "Parent" => racine, "Contents" => c };
            pages.push(d.add_object(page).into());
        }
        let premiere = pages[0].clone();
        d.objects.insert(
            racine,
            dictionary! {
                "Type" => "Pages", "Count" => pages.len() as i64, "Kids" => pages,
                "MediaBox" => vec![0.into(), 0.into(), largeur.into(), 800.into()],
                "Resources" => dictionary! { "Font" => dictionary! { "F1" => police } },
            }
            .into(),
        );
        let mut catalogue = dictionary! { "Type" => "Catalog", "Pages" => racine };
        if plan {
            let o = d.new_object_id();
            let chapitre = d.add_object(dictionary! {
                "Title" => Object::string_literal("Chapitre"), "Parent" => o,
                "Dest" => vec![premiere, "Fit".into()],
            });
            d.objects.insert(
                o,
                dictionary! { "First" => chapitre, "Last" => chapitre, "Count" => 1 }.into(),
            );
            catalogue.set("Outlines", o);
        }
        let c = d.add_object(catalogue);
        d.trailer.set("Root", c);
        d.save(chemin).unwrap();
    }

    #[test]
    fn reunit_dans_l_ordre_avec_formats_et_signets() {
        let d = dossier("reunir");
        let (a, b, s) = (d.join("a.pdf"), d.join("b.pdf"), d.join("s.pdf"));
        pdf(&a, &["un", "deux"], 600, false);
        pdf(&b, &["trois"], 900, true);
        reunir(&[("Été".into(), a), ("B".into(), b)], &s).unwrap();

        let r = Document::load(&s).unwrap();
        let pages = r.get_pages();
        assert_eq!(pages.len(), 3);
        for (n, t, largeur) in [(1, "un", 600), (2, "deux", 600), (3, "trois", 900)] {
            assert_eq!(r.extract_text(&[n]).unwrap().trim(), t);
            let boite = r.get_dictionary(pages[&n]).unwrap().get(b"MediaBox").unwrap();
            assert_eq!(boite.as_array().unwrap()[2].as_i64().unwrap(), largeur);
        }
        let suivre = |id: ObjectId, cle: &str| {
            r.get_dictionary(id).unwrap().get(cle.as_bytes()).unwrap().as_reference().unwrap()
        };
        let plan = r.catalog().unwrap().get(b"Outlines").unwrap().as_reference().unwrap();
        let premier = suivre(plan, "First");
        let titre = r.get_dictionary(premier).unwrap().get(b"Title").unwrap();
        assert_eq!(titre.as_str().unwrap(), b"\xFE\xFF\x00\xC9\x00t\x00\xE9");
        let second = suivre(premier, "Next");
        assert_eq!(second, suivre(plan, "Last"));
        assert_eq!(suivre(suivre(second, "First"), "Parent"), second);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn ne_remplace_pas_un_pdf_existant() {
        let d = dossier("noms");
        fs::write(d.join("a.pdf"), "x").unwrap();
        fs::write(d.join("a (2).pdf"), "x").unwrap();
        assert_eq!(nom_libre(&d, "a"), d.join("a (3).pdf"));
        assert_eq!(nom_libre(&d, "v1.2"), d.join("v1.2.pdf"));
        fs::remove_dir_all(d).unwrap();
    }

    /// À lancer là où Word ou LibreOffice est installé : `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn conversion_reelle() {
        let d = dossier("reel");
        let f = [docx(&d, "b.docx", &["Bonjour", "Page deux"]), docx(&d, "a.docx", &["Fin"])];
        let non = AtomicBool::new(false);
        let s = d.join("s.pdf");
        let mut etapes = vec![];
        convertir(&f, &Sortie::Unique(s.clone()), &non, |n| etapes.push(n)).unwrap();
        assert_eq!(etapes, [1, 2]);
        assert_eq!(Document::load(&s).unwrap().get_pages().len(), 3);

        convertir(&f, &Sortie::Dossier(d.clone()), &non, |_| {}).unwrap();
        assert_eq!(Document::load(d.join("b.pdf")).unwrap().get_pages().len(), 2);
        assert_eq!(Document::load(d.join("a.pdf")).unwrap().get_pages().len(), 1);

        let oui = AtomicBool::new(true);
        let rien = d.join("rien.pdf");
        assert!(convertir(&f, &Sortie::Unique(rien.clone()), &oui, |_| {}).is_err());
        assert!(!rien.exists());
        fs::remove_dir_all(d).unwrap();
    }
}
