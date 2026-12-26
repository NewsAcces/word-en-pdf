#![windows_subsystem = "windows"]

#[cfg(windows)]
mod com;
mod pdf;
mod ui;
mod word;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

pub fn en_tache<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> std::thread::JoinHandle<T> {
    std::thread::Builder::new().stack_size(32 << 20).spawn(f).expect("création de tâche")
}

/// Sans fenêtre : `--pdf sortie.pdf a.docx b.docx` ou `--separes dossier a.docx b.docx`
fn ligne_de_commande(args: &[String]) -> i32 {
    let [mode, sortie, fichiers @ ..] = args else {
        eprintln!("Usage : --pdf sortie.pdf a.docx b.docx  ou  --separes dossier a.docx b.docx");
        return 2;
    };
    let sortie = if mode == "--pdf" {
        pdf::Sortie::Unique(sortie.into())
    } else {
        pdf::Sortie::Dossier(sortie.into())
    };
    let fichiers: Vec<PathBuf> = fichiers.iter().map(PathBuf::from).collect();
    let tache =
        en_tache(move || pdf::convertir(&fichiers, &sortie, &AtomicBool::new(false), |_| {}));
    match tache.join() {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => {
            eprintln!("{e}");
            1
        }
        Err(_) => 3,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--pdf" || a == "--separes") {
        std::process::exit(ligne_de_commande(&args));
    }
    // Fichiers déposés sur l'icône de l'application.
    let fichiers: Vec<PathBuf> = args.iter().map(PathBuf::from).collect();
    let icone = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icone.png"));
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Word en PDF")
            .with_inner_size([980.0, 660.0])
            .with_min_inner_size([740.0, 520.0])
            .with_icon(icone.unwrap_or_default()),
        centered: true,
        ..Default::default()
    };
    let lancement = eframe::run_native(
        "Word en PDF",
        options,
        Box::new(|cc| {
            ui::preparer(&cc.egui_ctx);
            Ok(Box::new(ui::App::new(&cc.egui_ctx, fichiers)))
        }),
    );
    if let Err(e) = lancement {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Word en PDF")
            .set_description(format!("L'application n'a pas pu s'ouvrir.\n{e}"))
            .show();
    }
}
