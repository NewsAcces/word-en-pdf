//! L'interface : la pile de fichiers à gauche, le résultat à droite.

use crate::pdf::{self, Sortie};
use crate::{en_tache, word};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, FontFamily, FontId, Id, Key, Modifiers,
    Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
    WidgetType,
};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const HAUTEUR: f32 = 62.0;
const PAS: f32 = HAUTEUR + 8.0;
const PANNEAU: f32 = 292.0;
const ANNULABLE: Duration = Duration::from_secs(7);

// --- Couleurs -----------------------------------------------------------------

#[derive(Clone, Copy)]
struct Teintes {
    fond: Color32,
    surface: Color32,
    survol: Color32,
    encre: Color32,
    doux: Color32,
    bord: Color32,
    accent: Color32,
    accent_vif: Color32,
    erreur: Color32,
    succes: Color32,
    papier: Color32,
    ligne: Color32,
}

const fn c(hexa: u32) -> Color32 {
    Color32::from_rgb((hexa >> 16) as u8, (hexa >> 8) as u8, hexa as u8)
}

const CLAIR: Teintes = Teintes {
    fond: c(0xEDF0F5),
    surface: c(0xFFFFFF),
    survol: c(0xF6F8FC),
    encre: c(0x17202E),
    doux: c(0x566274),
    bord: c(0xD6DDE7),
    accent: c(0x2459C4),
    accent_vif: c(0x1B479F),
    erreur: c(0xB3321F),
    succes: c(0x1B7A4B),
    papier: c(0xFFFFFF),
    ligne: c(0xDFE4EC),
};

const SOMBRE: Teintes = Teintes {
    fond: c(0x12161D),
    surface: c(0x1C222C),
    survol: c(0x242C38),
    encre: c(0xE9EDF4),
    doux: c(0x9DA9BB),
    bord: c(0x303A48),
    accent: c(0x3A6BD6),
    accent_vif: c(0x4A7BE6),
    erreur: c(0xFF8A75),
    succes: c(0x5CC994),
    papier: c(0x262E3A),
    ligne: c(0x3C4757),
};

/// Une couleur par document : la même dans la liste et dans l'aperçu.
const DOCS: [Color32; 6] =
    [c(0x2F66D0), c(0x0E8577), c(0xB86A12), c(0xB5446E), c(0x7352C0), c(0x55802A)];

fn teintes(ctx: &egui::Context) -> Teintes {
    if ctx.theme() == egui::Theme::Dark { SOMBRE } else { CLAIR }
}

fn fort(taille: f32) -> FontId {
    FontId::new(taille, FontFamily::Name("fort".into()))
}

fn normal(taille: f32) -> FontId {
    FontId::proportional(taille)
}

pub fn preparer(ctx: &egui::Context) {
    let mut polices = egui::FontDefinitions::default();
    let candidats: [(&str, &str, u32); 4] = if cfg!(target_os = "macos") {
        let h = "/System/Library/Fonts/HelveticaNeue.ttc";
        let a = "/System/Library/Fonts/Supplemental/Arial Bold.ttf";
        [("texte", h, 0), ("fort", h, 1), ("texte", h, 0), ("fort", a, 0)]
    } else {
        [
            ("texte", "C:\\Windows\\Fonts\\segoeui.ttf", 0),
            ("fort", "C:\\Windows\\Fonts\\seguisb.ttf", 0),
            ("texte", "C:\\Windows\\Fonts\\arial.ttf", 0),
            ("fort", "C:\\Windows\\Fonts\\arialbd.ttf", 0),
        ]
    };
    for (nom, chemin, index) in candidats {
        if polices.font_data.contains_key(nom) {
            continue;
        }
        if let Ok(octets) = std::fs::read(chemin) {
            let mut d = egui::FontData::from_owned(octets);
            d.index = index;
            polices.font_data.insert(nom.into(), Arc::new(d));
        }
    }
    let secours = polices.families[&FontFamily::Proportional].clone();
    for (famille, nom) in
        [(FontFamily::Proportional, "texte"), (FontFamily::Name("fort".into()), "fort")]
    {
        let mut liste = secours.clone();
        if polices.font_data.contains_key(nom) {
            liste.insert(0, nom.into());
        }
        polices.families.insert(famille, liste);
    }
    ctx.set_fonts(polices);

    for (theme, t) in [(egui::Theme::Light, CLAIR), (egui::Theme::Dark, SOMBRE)] {
        ctx.style_mut_of(theme, |s| {
            let v = &mut s.visuals;
            v.panel_fill = t.fond;
            v.window_fill = t.surface;
            v.override_text_color = Some(t.encre);
            v.selection.bg_fill = t.accent;
            v.selection.stroke = Stroke::new(2.0_f32, t.accent);
            for w in [
                &mut v.widgets.inactive,
                &mut v.widgets.hovered,
                &mut v.widgets.active,
                &mut v.widgets.open,
            ] {
                w.corner_radius = CornerRadius::same(8);
            }
            s.spacing.item_spacing = vec2(8.0, 8.0);
            s.spacing.scroll = egui::style::ScrollStyle::thin();
        });
    }
}

// --- Données --------------------------------------------------------------------

#[derive(Clone)]
struct Fiche {
    id: u64,
    chemin: PathBuf,
    /// Absent tant que le fichier n'a pas été examiné.
    infos: Option<Result<Infos, String>>,
    couleur: Color32,
}

#[derive(Clone)]
struct Infos {
    pages: Option<u32>,
    octets: u64,
}

impl Fiche {
    fn nom(&self) -> String {
        self.chemin.file_stem().unwrap_or_default().to_string_lossy().into_owned()
    }

    fn pages(&self) -> Option<u32> {
        self.infos.as_ref()?.as_ref().ok()?.pages
    }

    fn detail(&self) -> String {
        let dossier = self
            .chemin
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        let mut v: Vec<String> = Vec::new();
        match &self.infos {
            None => v.push("Lecture…".into()),
            Some(Err(e)) => return e.clone(),
            Some(Ok(i)) => {
                v.extend(i.pages.map(pluriel_pages));
                v.push(taille(i.octets));
            }
        }
        v.extend(dossier);
        v.join("  ·  ")
    }
}

fn pluriel_pages(n: u32) -> String {
    format!("{n} page{}", if n > 1 { "s" } else { "" })
}

fn taille(o: u64) -> String {
    if o < 1 << 20 {
        format!("{} Ko", o.div_ceil(1024))
    } else {
        format!("{:.1} Mo", o as f64 / 1_048_576.0).replace('.', ",")
    }
}

fn examiner(chemin: &Path) -> Result<Infos, String> {
    word::examiner(chemin).map(|(octets, pages)| Infos { pages, octets })
}

enum Nouvelle {
    Infos(u64, Result<Infos, String>),
    Etape(usize),
    Fin(Result<Sortie, String>),
}

#[derive(PartialEq)]
enum Etat {
    Repos,
    EnCours { fait: usize, total: usize },
    Fini(Sortie),
    Echec(String),
}

/// Actions qui ouvrent une fenêtre du système, traitées hors du dessin.
enum Demande {
    Choisir,
    Enregistrer,
}

struct Annulation {
    avant: Vec<Fiche>,
    texte: String,
    depuis: Instant,
}

struct Glisse {
    id: u64,
    /// Distance entre le pointeur et le haut de la carte.
    prise: f32,
}

pub struct App {
    fiches: Vec<Fiche>,
    suivant: u64,
    un_seul: bool,
    etat: Etat,
    glisse: Option<Glisse>,
    annulation: Option<Annulation>,
    avis: Option<(String, Instant)>,
    demande: Option<Demande>,
    envoi: Sender<Nouvelle>,
    reception: Receiver<Nouvelle>,
    annuler_tout: Arc<AtomicBool>,
    tache: Option<JoinHandle<()>>,
}

impl App {
    pub fn new(ctx: &egui::Context, fichiers: Vec<PathBuf>) -> Self {
        let (envoi, reception) = channel();
        let mut app = App {
            fiches: vec![],
            suivant: 0,
            un_seul: true,
            etat: Etat::Repos,
            glisse: None,
            annulation: None,
            avis: None,
            demande: None,
            envoi,
            reception,
            annuler_tout: Arc::default(),
            tache: None,
        };
        app.ajouter(ctx, fichiers);
        app
    }

    fn occupe(&self) -> bool {
        matches!(self.etat, Etat::EnCours { .. })
    }

    fn changer(&mut self) {
        if !self.occupe() {
            self.etat = Etat::Repos;
        }
    }

    fn ajouter(&mut self, ctx: &egui::Context, chemins: Vec<PathBuf>) {
        if self.occupe() || chemins.is_empty() {
            return;
        }
        let recu = chemins.len();
        let mut a_lire = vec![];
        for chemin in chemins {
            let accepte = word::accepte(&chemin);
            let temporaire =
                chemin.file_name().is_some_and(|n| n.to_string_lossy().starts_with("~$"));
            if !accepte || temporaire || chemin.is_dir() {
                continue;
            }
            let id = self.suivant;
            self.suivant += 1;
            a_lire.push((id, chemin.clone()));
            let couleur = DOCS[id as usize % DOCS.len()];
            self.fiches.push(Fiche { id, chemin, infos: None, couleur });
        }
        let refuses = recu - a_lire.len();
        if refuses > 0 {
            let t = if refuses == 1 {
                "1 élément ignoré : seuls les fichiers Word sont acceptés".to_string()
            } else {
                format!("{refuses} éléments ignorés : seuls les fichiers Word sont acceptés")
            };
            self.avis = Some((t, Instant::now()));
        }
        if a_lire.is_empty() {
            return;
        }
        self.annulation = None;
        self.changer();
        let (envoi, ctx) = (self.envoi.clone(), ctx.clone());
        en_tache(move || {
            for (id, chemin) in a_lire {
                let _ = envoi.send(Nouvelle::Infos(id, examiner(&chemin)));
                ctx.request_repaint();
            }
        });
    }

    fn retirer(&mut self, garder: impl Fn(&Fiche) -> bool) {
        if self.occupe() {
            return;
        }
        let avant = self.fiches.clone();
        self.fiches.retain(garder);
        let n = avant.len() - self.fiches.len();
        if n > 0 {
            let texte = if n == 1 { "Fichier retiré".into() } else { format!("{n} fichiers retirés") };
            self.annulation = Some(Annulation { avant, texte, depuis: Instant::now() });
            self.avis = None;
            self.changer();
        }
    }

    fn annuler(&mut self) {
        if let Some(a) = self.annulation.take().filter(|_| !self.occupe()) {
            self.fiches = a.avant;
            self.changer();
        }
    }

    fn deplacer(&mut self, i: usize, vers: usize) {
        if self.occupe() || i == vers || vers >= self.fiches.len() {
            return;
        }
        let f = self.fiches.remove(i);
        self.fiches.insert(vers, f);
        self.annulation = None;
        self.changer();
    }

    fn trier(&mut self) {
        if self.occupe() {
            return;
        }
        self.fiches.sort_by_cached_key(|f| cle_de_tri(&f.nom()));
        self.annulation = None;
        self.changer();
    }

    /// Ce qui empêche de convertir, ou rien si tout est prêt.
    fn blocage(&self) -> Option<&'static str> {
        if self.fiches.iter().any(|f| matches!(f.infos, Some(Err(_)))) {
            Some("Retire les fichiers en rouge pour continuer")
        } else {
            self.fiches.is_empty().then_some("Ajoute au moins un fichier")
        }
    }

    fn convertir(&mut self, ctx: &egui::Context, sortie: Sortie) {
        let chemins: Vec<PathBuf> = self.fiches.iter().map(|f| f.chemin.clone()).collect();
        self.etat = Etat::EnCours { fait: 0, total: chemins.len() };
        self.glisse = None;
        self.annuler_tout = Arc::default();
        let (envoi, ctx, annuler) = (self.envoi.clone(), ctx.clone(), self.annuler_tout.clone());
        self.tache = Some(en_tache(move || {
            let calcul = std::panic::AssertUnwindSafe(|| {
                pdf::convertir(&chemins, &sortie, &annuler, |n| {
                    let _ = envoi.send(Nouvelle::Etape(n));
                    ctx.request_repaint();
                })
            });
            let fin = std::panic::catch_unwind(calcul)
                .unwrap_or_else(|_| Err("Erreur inattendue pendant la conversion.".into()));
            let _ = envoi.send(Nouvelle::Fin(fin.map(|_| sortie)));
            ctx.request_repaint();
        }));
    }

    fn lire_nouvelles(&mut self) {
        while let Ok(n) = self.reception.try_recv() {
            match n {
                Nouvelle::Infos(id, infos) => {
                    let avant = self.annulation.iter_mut().flat_map(|a| &mut a.avant);
                    for f in self.fiches.iter_mut().chain(avant).filter(|f| f.id == id) {
                        f.infos = Some(infos.clone());
                    }
                }
                Nouvelle::Etape(n) => {
                    if let Etat::EnCours { fait, .. } = &mut self.etat {
                        *fait = n;
                    }
                }
                Nouvelle::Fin(Ok(s)) => self.etat = Etat::Fini(s),
                Nouvelle::Fin(Err(e)) => self.etat = Etat::Echec(e),
            }
        }
    }

    // --- Dessin ------------------------------------------------------------------

    fn dessiner(&mut self, ctx: &egui::Context) {
        self.lire_nouvelles();
        let t = teintes(ctx);
        let (deposes, survol) = ctx.input(|i| {
            let d: Vec<PathBuf> =
                i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect();
            (d, !i.raw.hovered_files.is_empty())
        });
        self.ajouter(ctx, deposes);
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::O)) && !self.occupe() {
            self.demande = Some(Demande::Choisir);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Z)) {
            self.annuler();
        }

        egui::SidePanel::right("final")
            .exact_width(PANNEAU)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(t.surface).inner_margin(24.0))
            .show(ctx, |ui| self.panneau(ui, t));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.fond).inner_margin(24.0))
            .show(ctx, |ui| {
                self.entete(ui, t);
                ui.add_space(14.0);
                if self.fiches.is_empty() {
                    self.accueil(ui, t);
                } else {
                    self.liste(ui, t);
                }
            });
        self.messages(ctx, t);
        if survol && !self.occupe() {
            let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::new("depot")));
            let r = ctx.screen_rect();
            p.rect_filled(r, 0, t.fond.gamma_multiply(0.92));
            p.rect_stroke(r.shrink(16.0), 14, Stroke::new(3.0_f32, t.accent), StrokeKind::Inside);
            p.text(r.center(), Align2::CENTER_CENTER, "Dépose tes fichiers", fort(26.0), t.encre);
        }
    }

    fn entete(&mut self, ui: &mut Ui, t: Teintes) {
        ui.horizontal(|ui| {
            ui.set_min_height(34.0);
            ui.label(egui::RichText::new("Word en PDF").font(fort(24.0)));
            if self.fiches.is_empty() {
                return;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let libre = !self.occupe();
                if bouton(ui, t, "Tout retirer", Genre::Discret, libre, None).clicked() {
                    self.retirer(|_| false);
                }
                let plusieurs = self.fiches.len() > 1;
                if bouton(ui, t, "Trier de A à Z", Genre::Discret, libre && plusieurs, None)
                    .clicked()
                {
                    self.trier();
                }
            });
        });
    }

    fn accueil(&mut self, ui: &mut Ui, t: Teintes) {
        let r = ui.available_rect_before_wrap();
        let reponse = ui.interact(r, Id::new("accueil"), Sense::click());
        let p = ui.painter().clone();
        let fond = if reponse.hovered() { t.survol } else { t.surface };
        p.rect_filled(r, 14, fond);
        pointilles(&p, r, t.bord);
        let m = r.center() - vec2(0.0, 96.0);
        // Trois feuilles qui se rassemblent.
        let ecart = ui.ctx().animate_bool(Id::new("feuilles"), reponse.hovered());
        for (i, x) in [(1usize, -1.0f32), (3, 1.0), (0, 0.0)] {
            let dx = x * egui::lerp(46.0..=24.0, ecart);
            let f = Rect::from_center_size(m + vec2(dx, x.abs() * 8.0), vec2(62.0, 84.0));
            feuille(&p, t, f, DOCS[i]);
        }
        p.text(
            r.center() + vec2(0.0, -22.0),
            Align2::CENTER_CENTER,
            "Glisse tes fichiers Word ici",
            fort(21.0),
            t.encre,
        );
        p.text(
            r.center() + vec2(0.0, 8.0),
            Align2::CENTER_CENTER,
            "Ils deviendront un seul PDF, ou un PDF chacun",
            normal(14.5),
            t.doux,
        );
        let b = Rect::from_center_size(r.center() + vec2(0.0, 58.0), vec2(196.0, 42.0));
        let mut enfant = ui.new_child(egui::UiBuilder::new().max_rect(b));
        let clic = bouton(&mut enfant, t, "Choisir des fichiers", Genre::Plein, true, Some(b.size()));
        if clic.clicked() || reponse.clicked() {
            self.demande = Some(Demande::Choisir);
        }
    }

    fn liste(&mut self, ui: &mut Ui, t: Teintes) {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let n = self.fiches.len();
            let largeur = ui.available_width() - 10.0;
            let (zone, _) =
                ui.allocate_exact_size(vec2(largeur, n as f32 * PAS + 54.0), Sense::hover());
            let mut action = None;

            if let Some(g) = &self.glisse {
                if let Some(p) = ui.ctx().pointer_latest_pos() {
                    let (id, prise) = (g.id, g.prise);
                    let vers = ((p.y - prise - zone.top()) / PAS).round().clamp(0.0, (n - 1) as f32);
                    if let Some(i) = self.fiches.iter().position(|f| f.id == id) {
                        self.deplacer(i, vers as usize);
                    }
                    let vue = ui.clip_rect();
                    if p.y < vue.top() + 36.0 {
                        ui.scroll_with_delta(vec2(0.0, 9.0));
                    } else if p.y > vue.bottom() - 36.0 {
                        ui.scroll_with_delta(vec2(0.0, -9.0));
                    }
                    ui.ctx().request_repaint();
                }
            }

            let tiree = self.glisse.as_ref().map(|g| g.id);
            let mut ordre: Vec<usize> = (0..n).collect();
            ordre.sort_by_key(|i| Some(self.fiches[*i].id) == tiree); // dessinée en dernier
            for i in ordre {
                let id = self.fiches[i].id;
                let cle = Id::new(("fiche", id));
                let mut y = ui.ctx().animate_value_with_time(cle, i as f32 * PAS, 0.14);
                let soulevee = tiree == Some(id);
                if soulevee {
                    if let (Some(p), Some(g)) = (ui.ctx().pointer_latest_pos(), &self.glisse) {
                        y = (p.y - g.prise - zone.top()).clamp(-10.0, n as f32 * PAS);
                    }
                }
                let r = Rect::from_min_size(zone.min + vec2(0.0, y), vec2(largeur, HAUTEUR));
                if let Some(a) = self.carte(ui, t, i, r, soulevee) {
                    action = Some(a);
                }
            }

            let r = Rect::from_min_size(
                zone.min + vec2(0.0, n as f32 * PAS),
                vec2(largeur, 46.0),
            );
            let libre = !self.occupe();
            let rep = ui.interact(r, Id::new("ajouter"), sens(libre));
            rep.widget_info(|| {
                WidgetInfo::labeled(WidgetType::Button, libre, "Ajouter des fichiers")
            });
            if rep.hovered() && libre {
                ui.painter().rect_filled(r, 12, t.surface);
            }
            pointilles(ui.painter(), r, if rep.has_focus() { t.accent } else { t.bord });
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                "+  Ajouter des fichiers",
                fort(14.5),
                if libre { t.encre } else { t.doux },
            );
            if rep.clicked() {
                self.demande = Some(Demande::Choisir);
            }

            match action {
                Some(Action::Deplacer(i, vers)) => self.deplacer(i, vers),
                Some(Action::Retirer(id)) => self.retirer(|f| f.id != id),
                None => {}
            }
        });
        if !ui.input(|i| i.pointer.any_down()) {
            self.glisse = None;
        }
    }

    fn carte(&mut self, ui: &mut Ui, t: Teintes, i: usize, r: Rect, soulevee: bool) -> Option<Action> {
        let n = self.fiches.len();
        let libre = !self.occupe();
        let f = self.fiches[i].clone();
        let cle = Id::new(("carte", f.id));
        let rep = ui.interact(r, cle, if libre { Sense::click_and_drag() } else { Sense::hover() });
        let nom = f.nom();
        rep.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Button, libre, format!("{}. {nom}", i + 1))
        });
        if rep.drag_started() {
            let origine = ui.input(|i| i.pointer.press_origin()).unwrap_or(r.center());
            self.glisse = Some(Glisse { id: f.id, prise: origine.y - r.top() });
        }
        if rep.clicked() {
            rep.request_focus();
        }
        let mut action = None;
        if rep.has_focus() {
            // Sans cela, les flèches feraient passer le focus à une autre carte.
            let fleches = egui::EventFilter { vertical_arrows: true, ..Default::default() };
            ui.memory_mut(|m| m.set_focus_lock_filter(cle, fleches));
            ui.input_mut(|k| {
                if k.consume_key(Modifiers::ALT, Key::ArrowUp) && i > 0 {
                    action = Some(Action::Deplacer(i, i - 1));
                } else if k.consume_key(Modifiers::ALT, Key::ArrowDown) && i + 1 < n {
                    action = Some(Action::Deplacer(i, i + 1));
                } else if k.consume_key(Modifiers::NONE, Key::Delete)
                    || k.consume_key(Modifiers::NONE, Key::Backspace)
                {
                    action = Some(Action::Retirer(f.id));
                }
            });
        }

        let dessus = self.glisse.is_none() && ui.rect_contains_pointer(r);
        let p = ui.painter().clone();
        if soulevee {
            p.add(
                egui::Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(60) }
                    .as_shape(r, 12),
            );
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if rep.hovered() && libre {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        let erreur = matches!(f.infos, Some(Err(_)));
        let bord = match () {
            _ if rep.has_focus() || soulevee => Stroke::new(2.0_f32, t.accent),
            _ if erreur => Stroke::new(1.5_f32, t.erreur),
            _ => Stroke::new(1.0_f32, t.bord),
        };
        let fond = if dessus || soulevee { t.survol } else { t.surface };
        p.rect(r, 12, fond, bord, StrokeKind::Inside);

        // Poignée, puis feuille numérotée à la couleur du document.
        for ligne in 0..3 {
            for col in 0..2 {
                let o = vec2(15.0 + col as f32 * 5.0, HAUTEUR / 2.0 + (ligne as f32 - 1.0) * 6.0);
                p.circle_filled(r.min + o, 1.4, t.doux);
            }
        }
        let page = Rect::from_min_size(r.min + vec2(34.0, 11.0), vec2(31.0, 40.0));
        p.rect_filled(page, 4, f.couleur);
        p.text(
            page.center(),
            Align2::CENTER_CENTER,
            (i + 1).to_string(),
            fort(if i < 99 { 16.0 } else { 12.0 }),
            Color32::WHITE,
        );

        let outils = (dessus || rep.has_focus()) && libre && !soulevee;
        let place = r.width() - 80.0 - if outils { 112.0 } else { 14.0 };
        ligne(&p, r.min + vec2(80.0, 11.0), &nom, fort(15.0), t.encre, place);
        let c = if erreur { t.erreur } else { t.doux };
        ligne(&p, r.min + vec2(80.0, 33.0), &f.detail(), normal(13.0), c, place);

        if outils {
            for (k, (icone, aide, actif, a)) in [
                (Icone::Haut, "Monter", i > 0, Action::Deplacer(i, i.saturating_sub(1))),
                (Icone::Bas, "Descendre", i + 1 < n, Action::Deplacer(i, i + 1)),
                (Icone::Croix, "Retirer", true, Action::Retirer(f.id)),
            ]
            .into_iter()
            .enumerate()
            {
                let o = pos2(r.right() - 108.0 + k as f32 * 33.0, r.center().y - 16.0);
                let b = Rect::from_min_size(o, vec2(32.0, 32.0));
                if bouton_icone(ui, t, b, Id::new((f.id, k)), icone, aide, actif).clicked() {
                    action = Some(a);
                }
            }
        }
        action
    }

    fn panneau(&mut self, ui: &mut Ui, t: Teintes) {
        ui.label(egui::RichText::new("Résultat").font(fort(17.0)));
        let n = self.fiches.len();
        let pages: Option<u32> = self.fiches.iter().map(Fiche::pages).sum();
        let resume = match (n, pages) {
            (0, _) => "Vide pour l'instant".to_string(),
            (_, Some(p)) => {
                format!("{n} fichier{}, {} au total", if n > 1 { "s" } else { "" }, pluriel_pages(p))
            }
            _ => format!("{n} fichier{}", if n > 1 { "s" } else { "" }),
        };
        ui.add_space(-4.0);
        ui.label(egui::RichText::new(resume).font(normal(13.5)).color(t.doux));
        ui.add_space(6.0);

        let bas = 236.0;
        let h = (ui.available_height() - bas).clamp(90.0, 330.0);
        let (zone, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        self.apercu(ui, t, zone);
        ui.add_space(8.0);

        let libre = !self.occupe();
        let avant = self.un_seul;
        interrupteur(ui, t, &mut self.un_seul, "Réunir en un seul PDF", libre);
        if self.un_seul != avant {
            self.changer();
        }
        ui.add_space(6.0);

        let large = vec2(ui.available_width(), 46.0);
        match &self.etat {
            Etat::EnCours { fait, total } => {
                let part = *fait as f32 / *total as f32;
                let part = ui.ctx().animate_value_with_time(Id::new("part"), part, 0.2);
                let (r, rep) = ui.allocate_exact_size(large, Sense::hover());
                let possible = !self.annuler_tout.load(Ordering::Relaxed);
                let texte = if possible {
                    format!("Conversion… {fait} sur {total}")
                } else {
                    "Annulation…".to_string()
                };
                rep.widget_info(|| WidgetInfo::labeled(WidgetType::ProgressIndicator, true, &texte));
                ui.painter().rect_filled(r, 10, t.bord);
                let mut plein = r;
                plein.set_width(r.width() * part);
                ui.painter().with_clip_rect(plein).rect_filled(r, 10, t.accent.gamma_multiply(0.45));
                ui.painter().text(r.center(), Align2::CENTER_CENTER, texte, fort(14.5), t.encre);
                let petit = Some(vec2(large.x, 36.0));
                if bouton(ui, t, "Annuler", Genre::Bord, possible, petit).clicked() {
                    self.annuler_tout.store(true, Ordering::Relaxed);
                }
            }
            Etat::Fini(Sortie::Dossier(d)) => {
                let d = d.clone();
                ui.ctx().animate_value_with_time(Id::new("part"), 0.0, 0.0);
                if bouton(ui, t, "Ouvrir le dossier", Genre::Plein, true, Some(large)).clicked() {
                    ouvrir(&d);
                }
                let petit = Some(vec2(large.x, 36.0));
                if bouton(ui, t, "Reconvertir", Genre::Bord, true, petit).clicked() {
                    self.demande = Some(Demande::Enregistrer);
                }
                message(ui, t.succes, &format!("{n} PDF enregistré{}", if n > 1 { "s" } else { "" }));
            }
            Etat::Fini(Sortie::Unique(p)) => {
                let p = p.clone();
                let nom = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                ui.ctx().animate_value_with_time(Id::new("part"), 0.0, 0.0);
                if bouton(ui, t, "Ouvrir le PDF", Genre::Plein, true, Some(large)).clicked() {
                    ouvrir(&p);
                }
                let petit = vec2((large.x - 8.0) / 2.0, 36.0);
                ui.horizontal(|ui| {
                    if bouton(ui, t, "Voir le dossier", Genre::Bord, true, Some(petit)).clicked() {
                        montrer(&p);
                    }
                    if bouton(ui, t, "Reconvertir", Genre::Bord, true, Some(petit)).clicked() {
                        self.demande = Some(Demande::Enregistrer);
                    }
                });
                message(ui, t.succes, &format!("Enregistré : {nom}"));
            }
            _ => {
                let blocage = self.blocage();
                let pret = blocage.is_none();
                if bouton(ui, t, "Convertir en PDF", Genre::Plein, pret, Some(large)).clicked() {
                    self.demande = Some(Demande::Enregistrer);
                }
                if let Etat::Echec(e) = &self.etat {
                    message(ui, t.erreur, e);
                } else if let Some(b) = blocage {
                    message(ui, t.doux, b);
                } else {
                    message(ui, t.doux, "Tes fichiers d'origine ne changent pas");
                }
            }
        }
    }

    /// Des feuilles séparées, une par document.
    fn apercu_separe(&self, ui: &Ui, t: Teintes, zone: Rect) {
        let total = self.fiches.len();
        let n = total.min(9);
        let colonnes = (n as f32).sqrt().ceil();
        let lignes = (n as f32 / colonnes).ceil();
        let case = vec2(zone.width() / colonnes, zone.height() / lignes);
        let h = (case.y - 12.0).min((case.x - 14.0) * 1.414).min(150.0);
        for (i, f) in self.fiches.iter().take(n).enumerate() {
            let o = vec2(i as f32 % colonnes + 0.5, (i as f32 / colonnes).floor() + 0.5);
            let r = Rect::from_center_size(zone.min + o * case, vec2(h / 1.414, h));
            if i == 8 && total > 9 {
                let reste = format!("+{}", total - 8);
                ui.painter().text(r.center(), Align2::CENTER_CENTER, reste, fort(17.0), t.doux);
            } else {
                feuille(ui.painter(), t, r, f.couleur);
            }
        }
    }

    /// Une page miniature, partagée entre les documents selon leur longueur.
    fn apercu(&self, ui: &Ui, t: Teintes, zone: Rect) {
        if !self.un_seul && !self.fiches.is_empty() {
            return self.apercu_separe(ui, t, zone);
        }
        let p = ui.painter();
        let h = zone.height() - 14.0;
        let l = (h / 1.414).min(zone.width() - 20.0);
        let r = Rect::from_center_size(zone.center(), vec2(l, h));
        let n = self.fiches.len();
        for k in (1..=n.saturating_sub(1).min(2)).rev() {
            let d = k as f32 * 5.0;
            p.rect(r.translate(vec2(d, d)), 5, t.papier, Stroke::new(1.0_f32, t.bord), StrokeKind::Inside);
        }
        p.rect(r, 5, t.papier, Stroke::new(1.0_f32, t.bord), StrokeKind::Inside);
        if n == 0 {
            return;
        }
        let dedans = r.shrink2(vec2(14.0, 14.0));
        let poids: Vec<f32> =
            self.fiches.iter().map(|f| (f.pages().unwrap_or(2) as f32).sqrt()).collect();
        let total: f32 = poids.iter().sum();
        let p = p.with_clip_rect(r.intersect(ui.clip_rect()));
        let mut y = dedans.top();
        for (f, poids) in self.fiches.iter().zip(poids) {
            let cible = dedans.height() * poids / total;
            let part = ui.ctx().animate_value_with_time(Id::new(("part", f.id)), cible, 0.18);
            let bande = Rect::from_min_size(pos2(dedans.left(), y), vec2(dedans.width(), part));
            y += part;
            let marge = (part * 0.12).min(5.0);
            p.rect_filled(
                Rect::from_min_max(bande.min, pos2(bande.left() + 4.0, bande.bottom() - marge)),
                2,
                f.couleur,
            );
            let x = bande.left() + 12.0;
            if part < 12.0 {
                continue;
            }
            let titre = (part * 0.3).min(7.0);
            p.rect_filled(
                Rect::from_min_size(pos2(x, bande.top() + 1.0), vec2(dedans.width() * 0.5, titre)),
                2,
                f.couleur,
            );
            let mut ly = bande.top() + titre + 8.0;
            let mut k = f.id as usize;
            while ly + 3.0 < bande.bottom() - marge {
                let w = (dedans.width() - 12.0) * [1.0, 0.94, 0.98, 0.62][k % 4];
                p.rect_filled(Rect::from_min_size(pos2(x, ly), vec2(w, 3.0)), 1, t.ligne);
                ly += 8.0;
                k += 1;
            }
        }
    }

    fn messages(&mut self, ctx: &egui::Context, t: Teintes) {
        if self.annulation.as_ref().is_some_and(|a| a.depuis.elapsed() > ANNULABLE) {
            self.annulation = None;
        }
        if self.avis.as_ref().is_some_and(|a| a.1.elapsed() > ANNULABLE) {
            self.avis = None;
        }
        let (texte, annulable) = match (&self.avis, &self.annulation) {
            (Some((texte, _)), _) => (texte.clone(), false),
            (None, Some(a)) => (a.texte.clone(), true),
            _ => return,
        };
        ctx.request_repaint_after(Duration::from_millis(500));
        egui::Area::new(Id::new("message"))
            .anchor(Align2::CENTER_BOTTOM, vec2(-PANNEAU / 2.0, -22.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(t.encre)
                    .corner_radius(10)
                    .inner_margin(egui::Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 14.0;
                            ui.label(egui::RichText::new(texte).font(normal(14.0)).color(t.surface));
                            if annulable {
                                let l = egui::RichText::new("Annuler").font(fort(14.0)).color(t.surface).underline();
                                let b = egui::Button::new(l).frame(false);
                                if ui.add(b).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                    self.annuler();
                                }
                            }
                        });
                    });
            });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.dessiner(ctx);
        let dossier = self.fiches.first().and_then(|f| f.chemin.parent()).map(Path::to_path_buf);
        let dialogue = || {
            let d = rfd::FileDialog::new().set_parent(&*frame);
            match &dossier {
                Some(p) => d.set_directory(p),
                None => d,
            }
        };
        match self.demande.take() {
            Some(Demande::Choisir) => {
                let choix = dialogue()
                    .add_filter("Documents Word", &word::EXTENSIONS)
                    .set_title("Choisir des fichiers Word")
                    .pick_files();
                self.ajouter(ctx, choix.unwrap_or_default());
            }
            Some(Demande::Enregistrer) if !self.un_seul => {
                let choix = dialogue().set_title("Choisir le dossier des PDF").pick_folder();
                if let Some(d) = choix {
                    self.convertir(ctx, Sortie::Dossier(d));
                }
            }
            Some(Demande::Enregistrer) => {
                let nom = match &self.fiches[..] {
                    [seule] => format!("{}.pdf", seule.nom()),
                    _ => "Documents réunis.pdf".into(),
                };
                let choix = dialogue()
                    .add_filter("PDF", &["pdf"])
                    .set_title("Enregistrer le PDF")
                    .set_file_name(nom)
                    .save_file();
                if let Some(mut p) = choix {
                    if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
                        let mut nom = p.file_name().unwrap_or_default().to_os_string();
                        nom.push(".pdf");
                        p.set_file_name(nom);
                        if p.exists() {
                            let nom = p.file_name().unwrap().to_string_lossy().into_owned();
                            self.etat = Etat::Echec(format!(
                                "« {nom} » existe déjà : choisis un autre nom, ou sélectionne ce \
                                 fichier pour le remplacer."
                            ));
                            return;
                        }
                    }
                    self.convertir(ctx, Sortie::Unique(p));
                }
            }
            None => {}
        }
    }

    /// Laisse Word se fermer proprement si la fenêtre est fermée en pleine conversion.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.annuler_tout.store(true, Ordering::Relaxed);
        if let Some(t) = self.tache.take() {
            let _ = t.join();
        }
    }
}

enum Action {
    Deplacer(usize, usize),
    Retirer(u64),
}

/// Trie « Chapitre 2 » avant « Chapitre 10 », sans tenir compte des majuscules.
fn cle_de_tri(nom: &str) -> Vec<(String, u64)> {
    let mut v = vec![(String::new(), 0u64)];
    let mut dans_nombre = false;
    for ch in nom.to_lowercase().chars() {
        let ch = match ch {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        };
        if let Some(d) = ch.to_digit(10) {
            let n = &mut v.last_mut().unwrap().1;
            *n = n.saturating_mul(10).saturating_add(d as u64);
            dans_nombre = true;
        } else {
            if std::mem::take(&mut dans_nombre) {
                v.push((String::new(), 0));
            }
            v.last_mut().unwrap().0.push(ch);
        }
    }
    v
}

// --- Éléments de dessin ------------------------------------------------------------

#[derive(PartialEq, Clone, Copy)]
enum Genre {
    Plein,
    Bord,
    Discret,
}

fn sens(actif: bool) -> Sense {
    if actif { Sense::click() } else { Sense::hover() }
}

fn bouton(ui: &mut Ui, t: Teintes, texte: &str, genre: Genre, actif: bool, taille: Option<Vec2>) -> Response {
    let police = if genre == Genre::Plein { fort(15.5) } else { fort(14.0) };
    let g = ui.painter().layout_no_wrap(texte.into(), police, Color32::PLACEHOLDER);
    let taille = taille.unwrap_or(g.size() + vec2(24.0, 14.0));
    let (r, rep) = ui.allocate_exact_size(taille, sens(actif));
    rep.widget_info(|| WidgetInfo::labeled(WidgetType::Button, actif, texte));
    let vif = actif && (rep.hovered() || rep.has_focus());
    let (fond, encre, bord) = match genre {
        Genre::Plein if !actif => (t.bord, t.doux, Color32::TRANSPARENT),
        Genre::Plein => (if vif { t.accent_vif } else { t.accent }, Color32::WHITE, Color32::TRANSPARENT),
        Genre::Bord => (if vif { t.survol } else { t.surface }, t.encre, t.bord),
        Genre::Discret => (
            if vif { t.surface } else { Color32::TRANSPARENT },
            if actif { t.encre } else { t.doux },
            Color32::TRANSPARENT,
        ),
    };
    ui.painter().rect(r, 10, fond, Stroke::new(1.0_f32, bord), StrokeKind::Inside);
    if rep.has_focus() {
        ui.painter().rect_stroke(r.expand(2.0), 12, Stroke::new(2.0_f32, t.accent), StrokeKind::Outside);
    }
    ui.painter().galley(r.center() - g.size() / 2.0, g, encre);
    if actif { rep.on_hover_cursor(egui::CursorIcon::PointingHand) } else { rep }
}

#[derive(Clone, Copy)]
enum Icone {
    Haut,
    Bas,
    Croix,
}

fn bouton_icone(ui: &Ui, t: Teintes, r: Rect, id: Id, icone: Icone, aide: &str, actif: bool) -> Response {
    let rep = ui.interact(r, id, sens(actif));
    rep.widget_info(|| WidgetInfo::labeled(WidgetType::Button, actif, aide));
    let p = ui.painter();
    if actif && (rep.hovered() || rep.has_focus()) {
        p.rect_filled(r, 8, t.bord);
    }
    let trait_ = Stroke::new(1.8_f32, if actif { t.encre } else { t.bord });
    let c = r.center();
    match icone {
        Icone::Haut | Icone::Bas => {
            let s = if matches!(icone, Icone::Haut) { -1.0 } else { 1.0 };
            let pointe = c + vec2(0.0, 6.0 * s);
            p.line_segment([c - vec2(0.0, 6.0 * s), pointe], trait_);
            for x in [-4.5, 4.5] {
                p.line_segment([pointe, pointe + vec2(x, -4.5 * s)], trait_);
            }
        }
        Icone::Croix => {
            for s in [-1.0, 1.0] {
                p.line_segment([c + vec2(-4.5, -4.5 * s), c + vec2(4.5, 4.5 * s)], trait_);
            }
        }
    }
    if actif {
        rep.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(aide)
    } else {
        rep
    }
}

fn interrupteur(ui: &mut Ui, t: Teintes, valeur: &mut bool, texte: &str, actif: bool) {
    let (r, mut rep) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), sens(actif));
    if rep.clicked() {
        *valeur = !*valeur;
        rep.mark_changed();
    }
    rep.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, actif, *valeur, texte));
    let p = ui.painter();
    let k = ui.ctx().animate_bool(rep.id, *valeur);
    let piste = Rect::from_center_size(pos2(r.right() - 19.0, r.center().y), vec2(38.0, 22.0));
    let eteint = t.doux.gamma_multiply(0.7);
    p.rect_filled(piste, 11, eteint.lerp_to_gamma(t.accent, k));
    if rep.has_focus() {
        p.rect_stroke(piste.expand(2.0), 13, Stroke::new(2.0_f32, t.accent), StrokeKind::Outside);
    }
    let x = egui::lerp(piste.left() + 11.0..=piste.right() - 11.0, k);
    p.circle_filled(pos2(x, piste.center().y), 8.0, Color32::WHITE);
    ligne(p, pos2(r.left(), r.center().y - 9.5), texte, normal(14.0), t.encre, r.width() - 46.0);
    if actif {
        rep.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
}

fn message(ui: &mut Ui, couleur: Color32, texte: &str) {
    ui.add(egui::Label::new(egui::RichText::new(texte).font(normal(13.5)).color(couleur)).wrap());
}

/// Une ligne de texte, coupée par « … » si elle est trop longue.
fn ligne(p: &Painter, o: Pos2, texte: &str, police: FontId, couleur: Color32, largeur: f32) {
    let mut job = egui::text::LayoutJob::simple_singleline(texte.into(), police, couleur);
    job.wrap = egui::text::TextWrapping::truncate_at_width(largeur.max(10.0));
    p.galley(o, p.layout_job(job), couleur);
}

fn pointilles(p: &Painter, r: Rect, couleur: Color32) {
    let r = r.shrink(1.0);
    let rayon = 12.0;
    let mut pts = Vec::new();
    for (centre, debut) in [
        (pos2(r.right() - rayon, r.top() + rayon), -90.0f32),
        (pos2(r.right() - rayon, r.bottom() - rayon), 0.0),
        (pos2(r.left() + rayon, r.bottom() - rayon), 90.0),
        (pos2(r.left() + rayon, r.top() + rayon), 180.0),
    ] {
        for k in 0..=6 {
            let a = (debut + k as f32 * 15.0).to_radians();
            pts.push(centre + vec2(a.cos(), a.sin()) * rayon);
        }
    }
    pts.push(pts[0]);
    p.extend(Shape::dashed_line(&pts, Stroke::new(1.5_f32, couleur), 6.0, 5.0));
}

fn feuille(p: &Painter, t: Teintes, r: Rect, couleur: Color32) {
    p.rect(r, 5, t.papier, Stroke::new(1.0_f32, t.bord), StrokeKind::Inside);
    let d = r.shrink(r.width() * 0.16);
    p.rect_filled(Rect::from_min_size(d.min, vec2(d.width() * 0.7, 6.0)), 2, couleur);
    for k in 0..((d.height() - 9.0) / 9.0).max(0.0) as usize {
        let w = d.width() * [1.0, 0.9, 1.0, 0.95, 0.55][k % 5];
        let o = d.min + vec2(0.0, 15.0 + k as f32 * 9.0);
        p.rect_filled(Rect::from_min_size(o, vec2(w, 3.0)), 1, t.ligne);
    }
}

// --- Système ----------------------------------------------------------------------

fn ouvrir(p: &Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(p).spawn();
    #[cfg(windows)]
    let _ = std::process::Command::new("rundll32.exe").arg("url.dll,FileProtocolHandler").arg(p).spawn();
}

fn montrer(p: &Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg("-R").arg(p).spawn();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let arg = format!("/select,\"{}\"", p.display());
        let _ = std::process::Command::new("explorer.exe").raw_arg(arg).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, RawInput};

    struct Banc {
        ctx: egui::Context,
        app: App,
        temps: f64,
    }

    impl Banc {
        fn new(noms: &[&str]) -> Self {
            let ctx = egui::Context::default();
            preparer(&ctx);
            let app = App::new(&ctx, noms.iter().map(|n| PathBuf::from(format!("{n}.docx"))).collect());
            let mut b = Banc { ctx, app, temps: 0.0 };
            for _ in 0..4 {
                b.image(vec![]);
            }
            b
        }

        fn image(&mut self, events: Vec<Event>) {
            self.temps += 0.25;
            let entree = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(980.0, 660.0))),
                time: Some(self.temps),
                events,
                ..Default::default()
            };
            let app = &mut self.app;
            let _ = self.ctx.run(entree, |ctx| app.dessiner(ctx));
        }

        fn appui(&mut self, p: Pos2, pressed: bool) {
            self.image(vec![
                Event::PointerMoved(p),
                Event::PointerButton {
                    pos: p,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }

        fn clic(&mut self, p: Pos2) {
            self.image(vec![Event::PointerMoved(p)]);
            self.appui(p, true);
            self.appui(p, false);
            for _ in 0..3 {
                self.image(vec![]); // laisse les cartes finir de glisser
            }
        }

        fn touche(&mut self, key: Key, modifiers: Modifiers) {
            self.image(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
            self.image(vec![]);
        }

        /// Centre de la carte d'un fichier.
        fn carte(&self, nom: &str) -> Pos2 {
            let f = self.app.fiches.iter().find(|f| f.nom() == nom).unwrap();
            self.ctx.read_response(Id::new(("carte", f.id))).unwrap().rect.center()
        }

        fn ordre(&self) -> Vec<String> {
            self.app.fiches.iter().map(Fiche::nom).collect()
        }
    }

    #[test]
    fn glisser_change_l_ordre() {
        let mut b = Banc::new(&["a", "b", "c", "d"]);
        let (depart, arrivee) = (b.carte("a"), b.carte("c"));
        b.appui(depart, true);
        b.image(vec![Event::PointerMoved(depart + vec2(0.0, 30.0))]);
        b.image(vec![Event::PointerMoved(arrivee)]);
        b.image(vec![]);
        b.appui(arrivee, false);
        b.image(vec![]);
        assert_eq!(b.ordre(), ["b", "c", "a", "d"]);
        assert!(b.app.glisse.is_none());
        // Après le lâcher, bouger la souris ne déplace plus rien.
        b.image(vec![Event::PointerMoved(depart)]);
        assert_eq!(b.ordre(), ["b", "c", "a", "d"]);
    }

    #[test]
    fn boutons_de_la_carte_et_annulation() {
        let mut b = Banc::new(&["a", "b", "c"]);
        let bouton = |b: &Banc, nom: &str, k: f32| {
            let c = b.carte(nom);
            let f = b.app.fiches.iter().find(|f| f.nom() == nom).unwrap();
            let r = b.ctx.read_response(Id::new(("carte", f.id))).unwrap().rect;
            pos2(r.right() - 92.0 + k * 33.0, c.y)
        };
        let p = bouton(&b, "a", 1.0);
        b.clic(p);
        assert_eq!(b.ordre(), ["b", "a", "c"]);
        let p = bouton(&b, "c", 0.0);
        b.clic(p);
        assert_eq!(b.ordre(), ["b", "c", "a"]);
        let p = bouton(&b, "c", 2.0);
        b.clic(p);
        assert_eq!(b.ordre(), ["b", "a"]);
        b.touche(Key::Z, Modifiers::COMMAND);
        assert_eq!(b.ordre(), ["b", "c", "a"]);
    }

    #[test]
    fn clavier() {
        let mut b = Banc::new(&["a", "b", "c"]);
        let p = b.carte("a");
        b.clic(p);
        b.touche(Key::ArrowDown, Modifiers::ALT);
        b.touche(Key::ArrowDown, Modifiers::ALT);
        assert_eq!(b.ordre(), ["b", "c", "a"]);
        b.touche(Key::Delete, Modifiers::NONE);
        assert_eq!(b.ordre(), ["b", "c"]);
    }

    #[test]
    fn fichiers_absents_bloquent_la_conversion() {
        let mut b = Banc::new(&["absent1", "absent2"]);
        for _ in 0..100 {
            if b.app.fiches.iter().all(|f| f.infos.is_some()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            b.image(vec![]);
        }
        assert!(b.app.blocage().unwrap().contains("rouge"));
        let ctx = b.ctx.clone();
        b.app.ajouter(&ctx, vec!["photo.png".into(), "~$a.docx".into()]);
        assert_eq!(b.app.fiches.len(), 2);
        assert!(b.app.avis.as_ref().unwrap().0.starts_with("2 éléments"));
    }

    /// À lancer là où Word ou LibreOffice est installé : `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn conversion_complete() {
        let d = word::tests::dossier("ui");
        let f = ["b", "a"].map(|n| word::tests::docx(&d, &format!("{n}.docx"), &[n])).to_vec();
        let mut b = Banc::new(&[]);
        let ctx = b.ctx.clone();
        b.app.ajouter(&ctx, f);
        assert!(b.app.blocage().is_none());
        b.app.convertir(&ctx, Sortie::Unique(d.join("s.pdf")));
        b.app.trier(); // sans effet pendant la conversion
        assert_eq!(b.ordre(), ["b", "a"]);
        for _ in 0..6000 {
            if !b.app.occupe() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            b.image(vec![]);
        }
        assert!(matches!(&b.app.etat, Etat::Fini(Sortie::Unique(p)) if p.exists()));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn tri_naturel() {
        let mut b = Banc::new(&["Chapitre 10", "chapitre 2", "École", "Annexe"]);
        b.app.trier();
        assert_eq!(b.ordre(), ["Annexe", "chapitre 2", "Chapitre 10", "École"]);
    }
}
