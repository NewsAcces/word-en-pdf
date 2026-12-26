//! Pilote Microsoft Word sous Windows, dans une instance invisible et séparée.

use std::mem::ManuallyDrop;
use std::path::Path;
use std::time::Duration;
use windows::core::{BSTR, GUID, HRESULT, PCWSTR};
use windows::Win32::System::Com::{
    CLSIDFromProgID, CoCreateInstance, CoInitializeEx, CoUninitialize, IDispatch,
    CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, DISPATCH_FLAGS, DISPATCH_METHOD,
    DISPATCH_PROPERTYGET, DISPATCH_PROPERTYPUT, DISPPARAMS, EXCEPINFO,
};
use windows::Win32::System::Ole::DISPID_PROPERTYPUT;
use windows::Win32::System::Variant::VARIANT;

const OCCUPE: HRESULT = HRESULT(0x80010001u32 as i32);
const FRANCAIS: u32 = 0x040C;

fn large(t: &str) -> Vec<u16> {
    t.encode_utf16().chain([0]).collect()
}

fn texte(t: &str) -> VARIANT {
    VARIANT::from(BSTR::from(t))
}

fn appeler(
    objet: &IDispatch,
    nom: &str,
    genre: DISPATCH_FLAGS,
    args: Vec<VARIANT>,
) -> Result<VARIANT, String> {
    let nom_large = large(nom);
    let mut id = 0i32;
    // Les arguments se donnent du dernier au premier.
    let mut args: Vec<VARIANT> = args.into_iter().rev().collect();
    let mut id_ecriture = DISPID_PROPERTYPUT;
    let mut params = DISPPARAMS {
        rgvarg: args.as_mut_ptr(),
        cArgs: args.len() as u32,
        ..Default::default()
    };
    if genre == DISPATCH_PROPERTYPUT {
        params.rgdispidNamedArgs = &mut id_ecriture;
        params.cNamedArgs = 1;
    }
    for _ in 0..300 {
        let mut retour = VARIANT::default();
        let mut details = EXCEPINFO::default();
        let r = unsafe {
            objet
                .GetIDsOfNames(&GUID::zeroed(), &PCWSTR(nom_large.as_ptr()), 1, FRANCAIS, &mut id)
                .and_then(|_| {
                    objet.Invoke(
                        id,
                        &GUID::zeroed(),
                        FRANCAIS,
                        genre,
                        &params,
                        Some(&mut retour),
                        Some(&mut details),
                        None,
                    )
                })
        };
        let description = ManuallyDrop::into_inner(details.bstrDescription).to_string();
        drop(ManuallyDrop::into_inner(details.bstrSource));
        drop(ManuallyDrop::into_inner(details.bstrHelpFile));
        match r {
            Ok(()) => return Ok(retour),
            // Word est momentanément occupé : on patiente.
            Err(e) if e.code() == OCCUPE => std::thread::sleep(Duration::from_millis(100)),
            Err(_) if !description.trim().is_empty() => {
                // Word ajoute « (C:\chemin\du\fichier) », déjà connu de l'utilisateur.
                let court = match description.find('(') {
                    Some(i) if i > 0 && description[i..].contains('\\') => &description[..i],
                    _ => &description,
                };
                return Err(court.split_whitespace().collect::<Vec<_>>().join(" "));
            }
            Err(e) => return Err(format!("Word a signalé une erreur ({})", e.message())),
        }
    }
    Err("Word ne répond pas".into())
}

fn objet(v: &VARIANT) -> Result<IDispatch, String> {
    IDispatch::try_from(v).map_err(|e| e.message())
}

/// Libère COM en dernier, après tous les objets de Word.
struct Com;

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

pub struct Word {
    app: IDispatch,
    _com: Com,
}

impl Word {
    /// Absent si Word n'est pas installé ou refuse de démarrer.
    pub fn demarrer() -> Option<Word> {
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok().map(|_| Com).ok()?;
        let nom = large("Word.Application");
        let app: IDispatch = unsafe {
            let classe = CLSIDFromProgID(PCWSTR(nom.as_ptr())).ok()?;
            CoCreateInstance(&classe, None, CLSCTX_LOCAL_SERVER).ok()?
        };
        let word = Word { app, _com: com };
        for (nom, valeur) in [
            ("Visible", VARIANT::from(false)),
            ("DisplayAlerts", VARIANT::from(0i32)),
            // Les macros des documents ne s'exécutent jamais.
            ("AutomationSecurity", VARIANT::from(3i32)),
        ] {
            appeler(&word.app, nom, DISPATCH_PROPERTYPUT, vec![valeur]).ok()?;
        }
        Some(word)
    }

    pub fn convertir(&self, source: &Path, pdf: &Path, balises: bool) -> Result<(), String> {
        let source = std::path::absolute(source).map_err(|e| e.to_string())?;
        let documents = objet(&appeler(&self.app, "Documents", DISPATCH_PROPERTYGET, vec![])?)?;
        // Un faux mot de passe : un fichier protégé échoue au lieu de poser une question invisible.
        let faux = || texte("\u{1}");
        let ouvert = appeler(
            &documents,
            "Open",
            DISPATCH_METHOD,
            vec![
                texte(&source.to_string_lossy()),
                VARIANT::from(false), // ConfirmConversions
                VARIANT::from(true),  // ReadOnly
                VARIANT::from(false), // AddToRecentFiles
                faux(),
                faux(),
                VARIANT::from(false), // Revert
                faux(),
                faux(),
                VARIANT::from(0i32), // Format automatique
            ],
        )?;
        let document = objet(&ouvert)?;
        let resultat = appeler(
            &document,
            "ExportAsFixedFormat",
            DISPATCH_METHOD,
            vec![
                texte(&pdf.to_string_lossy()),
                VARIANT::from(17i32), // PDF
                VARIANT::from(false), // Ne pas ouvrir ensuite
                VARIANT::from(0i32),  // Qualité d'impression
                VARIANT::from(0i32),  // Tout le document
                VARIANT::from(1i32),
                VARIANT::from(1i32),
                VARIANT::from(0i32), // Sans les marques de révision
                VARIANT::from(true), // Propriétés du document
                VARIANT::from(true), // Droits d'accès
                VARIANT::from(1i32), // Signets d'après les titres
                VARIANT::from(balises),
                VARIANT::from(true),  // Polices non intégrables en image
                VARIANT::from(false), // PDF/A
            ],
        );
        let _ = appeler(&document, "Close", DISPATCH_METHOD, vec![VARIANT::from(0i32)]);
        resultat.map(|_| ())
    }
}

impl Drop for Word {
    fn drop(&mut self) {
        let _ = appeler(&self.app, "Quit", DISPATCH_METHOD, vec![VARIANT::from(0i32)]);
    }
}
