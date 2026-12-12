//! The help panel "FCam Hilfe" (FCam 0.49.1): what FCam does and every form, field and panel,
//! in German, one tab per area. "FCam Hilfe" in the menu (the entry `about`) opens it and fills it.
//!
//! Each tab is a table of two columns, a term and its explanation, one short sentence per row, so
//! a narrow panel cuts off little. A row with an empty term goes on with the row above.

use serde_json::{Value, json};

use super::Cell;
use crate::{EntryError, Host};

/// The panel's id.
pub(crate) const HELP_PANEL: &str = "hilfe";

/// The two columns: data key and title.
pub(crate) const COLUMNS: &[(&str, &str)] = &[("term", "Begriff"), ("text", "Erklärung")];

/// One tab: its label, its data path and its rows (term, explanation).
pub(crate) struct Topic {
    pub(crate) label: &'static str,
    /// A paragraph above the table, fixed in the layout (a text widget shows its text as it is).
    pub(crate) intro: &'static str,
    pub(crate) bind: &'static str,
    pub(crate) rows: &'static [(&'static str, &'static str)],
}

/// The tabs, in the order a new user needs them.
pub(crate) const TOPICS: &[Topic] = &[
    Topic {
        label: "Start",
        intro: "FCam macht aus dem Modell NC-Programme. Der Weg: Maschine (wenn du willst), Aufspannung, Werkzeuge, Bearbeitungen, Bahnen ansehen, Programm schreiben, an der Maschine prüfen.",
        bind: "/start",
        rows: &[
            ("Version", concat!("FCam ", env!("CARGO_PKG_VERSION"), ", für SolidCraft 0.62 oder neuer")),
            ("FCam", "CAM in SolidCraft: 2,5D-Fräsen und Plasmaschneiden, NC-Programme aus dem Modell."),
            ("Arbeitsbereich", "„Fertigung“ hat alle FCam-Befehle im Menüband und die FCam-Panels rechts."),
            ("1. Maschine", "Menü „Maschine“: Verfahrwege, Drehzahl, Steuerung, Programmordner. Kann man auch weglassen."),
            ("2. Aufspannung", "Menü „Aufspannung“: legt den Job an, mit Lage, Nullpunkt, Rohteil und Steuerung."),
            ("3. Werkzeuge", "Menü „Werkzeug“ oder Panel „FCam Werkzeuge“: Werkzeuge in Job, Maschine oder Bibliothek."),
            ("4. Bearbeitungen", "Planen, Kontur / Tasche, Nut, Fase / Gravur, Bohren, Bohrbild, Helix / Gewinde."),
            ("5. Preview sketch", "Select a setup or operation, then Preview sketch. This saves a toolpath snapshot in model history."),
            ("6. Programm", "Menü „Job“, Aktion „Programm schreiben“: NC-Programm und Einrichteblatt."),
            ("7. Simulation", "Abtragssimulation, Bahnansicht und G-Code zeigt das Programm FCam-Fenster."),
            ("Vor dem Lauf", "Jedes Programm an der Maschine prüfen: Nullpunkt, Werkzeuglängen, Probelauf über dem Teil."),
            ("Übersicht", "Menü „Übersicht“ öffnet die Panels „FCam“, „FCam Werkzeuge“ und „FCam Maschinen“ wieder."),
            ("Rückgängig", "Jede Änderung von FCam ist ein Schritt, den Rückgängig zurücknimmt."),
            ("Dateien", "Maschinenliste, Werkzeugbibliothek, Programme und Einrichteblätter liegen im freigegebenen Ordner „cam“."),
        ],
    },
    Topic {
        label: "Job",
        intro: "Ein Job hält alles, was ein Teil braucht: seine Aufspannungen, Bearbeitungen und Werkzeuge. Der Dialog „Job“ zeigt ihn, schreibt das Programm und ordnet ihn; „Aktion“ sagt, was geschieht.",
        bind: "/job",
        rows: &[
            ("Job", "Alle Aufspannungen, Bearbeitungen und Werkzeuge eines Teils; er wird in der Konstruktion gespeichert."),
            ("Feld „Job“", "Der Name des Jobs; ein Modell kann mehrere Jobs haben (Standard „job“)."),
            ("Feld „Aufspannung“", "Für welche Aufspannung die Aktion gilt; leer: die aktuelle."),
            ("Feld „Bearbeitung“", "Die Nummer der Bearbeitung in dieser Aufspannung, wie im Panel „FCam“."),
            ("Aktion: Anzeigen", "Zeigt den Job mit Aufspannungen, Bearbeitungen und Werkzeugen."),
            ("Aktion: Programm schreiben", "Schreibt NC-Programm und Einrichteblatt der Aufspannung."),
            ("", "Vorher prüft FCam das Programm gegen Werkzeugweg und Maschine."),
            ("Feld „Datei“", "Name des Programms; leer: Jobname mit Endung der Steuerung, z. B. Platte.ngc."),
            ("", "Mehrere Aufspannungen: der Name der Aufspannung kommt dazu, z. B. „Platte Aufspannung 1.ngc“."),
            ("Programm speichern", "An: in den Ordner „cam“ und den Programmordner der Maschine. Aus: nur anzeigen."),
            ("Aktion: Bearbeitung ändern", "Öffnet das Formular der Bearbeitung mit ihren Werten; „Übernehmen“ ersetzt sie."),
            ("Aktion: Aktuelle Aufspannung", "Neue Bearbeitungen kommen in diese Aufspannung."),
            ("Aktion: Überspringen", "Die Bearbeitung bleibt im Job, kommt aber nicht ins Programm."),
            ("Aktion: Wieder aufnehmen", "Eine übersprungene Bearbeitung kommt wieder ins Programm."),
            ("Aktion: Verschieben", "Bearbeitung an die Stelle „Verschieben nach“ setzen; die Reihenfolge ist die des Programms."),
            ("Aktion: Umbenennen", "Gibt der Bearbeitung den Namen aus „Neuer Name“."),
            ("Aktion: Bearbeitung entfernen", "Nimmt die Bearbeitung aus der Aufspannung."),
            ("Aktion: Werkzeug tauschen", "Die Bearbeitung fräst mit „Werkzeug“ (Nummer im Job), wenn es dazu passt."),
            ("Aktion: Maschine des Jobs", "Der Job läuft auf dieser Maschine; Aufspannungen ohne eigene übernehmen ihre Steuerung."),
            ("", "Leer: keine Maschine."),
            ("Aktion: Maschine der Aufspannung", "Nur diese Aufspannung läuft auf der Maschine; leer oder „job“: die des Jobs."),
            ("Aktion: Job kopieren", "Kopiert den ganzen Job unter „Neuer Name“."),
            ("Aktion: Job umbenennen", "Gibt dem Job den Namen aus „Neuer Name“."),
            ("Aktion: Job löschen", "Löscht den ganzen Job (Rückgängig holt ihn zurück)."),
        ],
    },
    Topic {
        label: "Aufspannung",
        intro: "Eine Aufspannung ist eine Lage des Teils in der Maschine. Sie legt fest, woher das Werkzeug kommt, wo der Nullpunkt liegt, was das Rohteil ist und für welche Steuerung das Programm geschrieben wird.",
        bind: "/aufspannung",
        rows: &[
            ("Aufspannung", "Eine Lage des Teils in der Maschine: Richtung des Werkzeugs, Nullpunkt, Rohteil, Steuerung."),
            ("", "Ein Teil, das gewendet wird, hat zwei Aufspannungen; jede gibt ein eigenes Programm."),
            ("Neuer Job", "Legt den Job neu an und ersetzt einen gleichnamigen."),
            ("Aufspannung", "Leer: die aktuelle; ein neuer Name legt eine weitere Aufspannung an."),
            ("Maschine", "Die Maschine dieser Aufspannung; ihre Steuerung und ihr Werkzeugsatz gelten."),
            ("Werkzeug kommt von", "Aus welcher Richtung im Modell das Werkzeug kommt, z. B. „unten“ für ein gewendetes Teil."),
            ("Fläche oben anklicken", "Statt der Richtung: die Fläche, die in der Maschine nach oben zeigt."),
            ("X-Richtung", "Wohin X der Maschine im Modell zeigt, für ein auf dem Tisch gedrehtes Teil; Y folgt daraus."),
            ("", "Automatisch: wie die Lage es gibt. Nur quer zur Werkzeugachse, in Vierteldrehungen."),
            ("X-Richtung anklicken", "Eine gerade Kante entlang X, Y oder Z des Modells; X zeigt zu dem Ende, nahe dem du klickst."),
            ("Ansicht drehen", "Bei neuer Lage schaut die Ansicht aus der Werkzeugrichtung."),
            ("Nullpunkt", "Wo X0 Y0 Z0 des Programms liegt. Standard: am Rohteil, X min, Y min, oben."),
            ("", "„je Achse wählbar“: jede Achse von Rohteil, Modell oder angeklickt."),
            ("", "„Punkt anklicken“: Skizzenpunkt, Kreis oder Bohrung gibt die Mitte."),
            ("", "„je Achse eingeben“: Zahlen oder angeklickte Kanten und Flächen."),
            ("X / Y / Z anklicken", "Gibt nur diese Achse: ein Skizzenpunkt, eine Kante (ihr Ende nahe dem Klick, also eine Ecke),"),
            ("", "eine Fläche quer zur Achse, ein Kreis, eine Kreiskante oder Bohrung (die Mitte)."),
            ("Kasten X / Y / Z", "Welche Seite des Kastens: min, Mitte oder max."),
            ("Folgt dem Modell", "Nimmt den Nullpunkt vor jedem Programm neu vom Kasten, wenn sich das Modell ändert."),
            ("Rohteil", "Modellkasten + Zugabe, Kasten mit Maßen, Rundstab, Rohr, ein Konstruktionskörper"),
            ("", "oder „Vorige Aufspannung“: was die Aufspannung davor übrig lässt."),
            ("Zugabe je Seite", "Statt einer Zugabe rundum: X−, X+, Y−, Y+, unten und oben einzeln, in den Achsen des Modells."),
            ("Werkstoff", "Für Schnittdaten: Aluminium, Stahl, Edelstahl, Messing, Kunststoff, Holz oder keiner."),
            ("Steuerung", "Die Sprache des Programms; mit Maschine kommt sie von der Maschine."),
            ("Nullpunktspeicher", "1 bis 6: G54 bis G59, neu G54; 0: keiner, die Steuerung nimmt ihren aktuellen."),
            ("Aufspannung entfernen", "Nimmt die Aufspannung mit ihren Bearbeitungen aus dem Job."),
        ],
    },
    Topic {
        label: "Bearbeitungen",
        intro: "Jede Bearbeitung kommt in die aktuelle Aufspannung und wird in ihrer Reihenfolge ins Programm geschrieben. Geometrie wird im Modell angeklickt; das Werkzeug schlägt FCam aus den passenden vor.",
        bind: "/bearbeitungen",
        rows: &[
            ("Planen", "Fräst die Oberseite eines Körpers eben: Zickzack, eine Richtung oder Spirale."),
            ("", "Angeklickte Flächen, auch auf mehreren Höhen (oben zuerst): über offene Kanten hinaus, an Wänden innen."),
            ("", "Vor höheren Teilen des Körpers und anderen Körpern kürzt FCam den Überlauf und meldet die Stelle."),
            ("", "Spannmittel, die nicht als Körper im Modell sind, kennt FCam nicht."),
            ("Schlichtumlauf", "Planen von Flächen: zum Schluss eine Runde entlang der Flächenkante."),
            ("Abstand Nachbarn", "Planen von Flächen: so viel Luft bleibt zu anderen Körpern (Spanner); leer: 1 mm."),
            ("Kontur / Tasche", "Aus einer Skizze: außen, innen oder auf der Linie entlang, oder eine Tasche ausräumen."),
            ("", "Mit Stegen, Rampe, Eintauchbogen und Schlichtgang."),
            ("Eckenfreischnitt", "Fräst Innenecken frei (Dogbone), damit ein eckiges Teil hineinpasst (Tasche, Kontur außen oder innen)."),
            ("Restmaterial nach Ø", "Tasche: ein kleineres Werkzeug räumt nur, was ein größeres stehen ließ (Ecken, enge Stellen)."),
            ("", "Die größere Tasche kommt vorher, gleich tief und mit gleichem Aufmaß; eingetaucht wird, wo sie schon geräumt hat."),
            ("Nut", "Fräst entlang Skizzenkurven eine Nut mit Nutbreite."),
            ("Fase / Gravur", "Fase an Profilen mit Fasenfräser, oder Gravur entlang Kurven mit Stichel."),
            ("Bohren", "„Bohren aus Modell“: findet die Bohrungen in Körpern oder angeklickten Flächen."),
            ("Bohrbild", "Bohrt an Skizzenpunkten oder Kreismitten."),
            ("Helix / Gewinde", "Fräst Bohrungen auf einer Schraubenbahn, fräst Gewinde oder schneidet sie mit Gewindebohrer."),
            ("Werkzeug", "Liste passender Werkzeuge: erst die der Aufspannung (Maschine und Job), dann die Bibliothek."),
            ("", "„andere Nummer“ schaltet „Werkzeugnummer“ frei; „automatisch“ lässt FCam beim Bohren wählen."),
            ("Boden", "Wo der Fräser endet. Tiefe unter Fläche / Skizzenebene (Standard; zählt nie ab dem Rohteil),"),
            ("", "auf der Fläche / Skizzenebene, angeklickt (Fläche, Kante, Punkt), durch das Teil (+ Durchbruch) oder Z-Wert."),
            ("", "Rechteck und Bohrbild haben keine eigene Fläche: dort zählt die Tiefe ab dem Start."),
            ("Unter dem Rohteil", "Nie tiefer als 1 mm (oder der Durchbruch) unter die Rohteil-Unterkante: sonst lehnt FCam ab."),
            ("Schneidenlänge", "Schneidet ein Werkzeug tiefer ins Rohteil, als seine Schneide lang ist, warnt FCam."),
            ("Boden bei", "Fläche, gerade Kante, Punkt oder der Rand einer Bohrung (Kreis nicht am Anfang anklicken)."),
            ("Start", "Wo das Material beginnt: automatisch die Rohteil-Oberkante, ohne Job die Modell-Oberkante."),
            ("", "Sonst Körper-Oberkante, Fläche / Skizzenebene, angeklickt oder Z-Wert, jeweils mit Versatz."),
            ("Planen", "Ab Rohteil-Oberkante fräst es das ganze Rohteil bis auf die Höhe der Fläche, um Höheres herum."),
            ("Versatz Start", "Über (+) oder unter (−) dem gewählten Start, z. B. 0,5 mm über der Rohteil-Oberkante."),
            ("Anfahrt", "Jede Bearbeitung, auch nach dem Werkzeugwechsel: erst hoch auf die höchste Höhe des Programms,"),
            ("", "dann quer zum ersten Einstich, dann senkrecht hinunter."),
            ("Anfahrhöhe", "An der Maschine die Vorgabe, je Aufspannung änderbar: höchster Punkt des Programms,"),
            ("", "feste Sicherheitshöhe Z (nie tiefer als das Programm) oder G53 G0 Z0 (Maschine ganz oben)."),
            ("Zustellung", "Wie tief jeder Durchgang geht."),
            ("Bahnabstand", "Seitlicher Abstand der Bahnen beim Ausräumen und Planen."),
            ("Aufmaß", "Was für den Schlichtgang stehen bleibt (Wand und Boden)."),
            ("Spanbruch-Tiefe", "Bohren in Stufen; 0: in einem Zug."),
            ("Bohrzyklen", "Gibt G81 / G83 aus statt einzelner Bewegungen."),
            ("Kühlmittel", "Schaltet das Kühlmittel für die Bearbeitung ein."),
            ("Zum Job", "An: kommt in die aktuelle Aufspannung. Aus: nur ein Programm dieser einen Bearbeitung."),
            ("Ändern", "Im Panel „FCam“ eine Bearbeitung doppelklicken oder „Bearbeiten“."),
        ],
    },
    Topic {
        label: "Werkzeuge",
        intro: "Werkzeuge gibt es an drei Orten: im Job, im Werkzeugsatz einer Maschine und in deiner Bibliothek. Der Dialog „Werkzeug“ legt sie an, ändert, kopiert und übernimmt sie zwischen diesen Orten.",
        bind: "/werkzeuge",
        rows: &[
            ("Orte", "Werkzeuge gibt es im Job, im Werkzeugsatz einer Maschine und in der persönlichen Bibliothek."),
            ("Arten", "Schaftfräser, Kugelfräser, Torusfräser, Fasenfräser, Gravierstichel, Bohrer, Zentrierbohrer, Reibahle,"),
            ("", "Gewindebohrer, Gewindefräser."),
            ("Nummer", "Die Platznummer T in der Maschine; das Programm wechselt mit ihr."),
            ("Anlegen / ändern", "Legt das Werkzeug mit der Nummer an oder ändert es."),
            ("Neu anlegen", "Wie oben, lehnt aber eine belegte Nummer ab."),
            ("Bibliothek zeigen", "Zeigt die Bibliothek und welche Werkzeuge zu Bohrungen und Bearbeitungen passen."),
            ("Passende übernehmen", "Holt, was passt, aus der Bibliothek in den Job."),
            ("Kopieren", "Kopiert Werkzeuge zwischen Job, Maschine und Bibliothek („Ziel“, „Aus Job“, „Aus Maschine“)."),
            ("Nummer ändern", "Gibt einem Werkzeug eine neue Nummer; Bearbeitungen folgen."),
            ("Schnittdaten", "Vorschub und Drehzahl; leer: FCam rechnet sie aus Werkstoff und Werkzeug."),
            ("Panel", "„FCam Werkzeuge“: Liste aller Werkzeuge, „Neues Werkzeug“, „Bearbeiten“ per Doppelklick."),
            ("Filter", "Art, Ø ab, Ø bis, Schneide ab und Suche; „Filter leeren“ zeigt wieder alle."),
        ],
    },
    Topic {
        label: "Maschinen",
        intro: "Die Maschinenliste beschreibt deine Maschinen. FCam prüft jedes Programm gegen die Maschine seiner Aufspannung und schreibt es in ihrer Sprache, mit ihrer Endung und in ihren Programmordner.",
        bind: "/maschinen",
        rows: &[
            ("Maschinenliste", "Alle Maschinen, gespeichert im Ordner „cam“; jeder Job kann eine davon nutzen."),
            ("Name", "Ein vorhandener Name ändert die Maschine, ein neuer legt eine an."),
            ("Art", "Fräse oder Plasma-Tisch."),
            ("Verfahrwege", "X, Y und Z min / max: FCam lehnt Programme ab, die mehr Weg brauchen."),
            ("Drehzahl, Vorschub, Leistung", "Grenzen der Maschine; zu schnell oder zu stark lehnt FCam ab."),
            ("Post", "Die Steuerung: linuxcnc, centroid, fanuc, grbl, heidenhain, mach3, plasma, rs274, sinumerik."),
            ("Programmordner", "Wohin Programm und Einrichteblatt zusätzlich kommen: ein Ordner in „cam“ oder ein ganzer Pfad."),
            ("Endung", "Die Dateiendung der Programme, z. B. nc; leer: die der Steuerung."),
            ("Vor Werkzeugwechsel", "Zeilen vor jedem Werkzeugwechsel, getrennt mit |, z. B. G53 G0 Z0."),
            ("", "Danach fährt das Werkzeug erst in XY und senkt dann Z ab."),
            ("Parken am Ende", "Zeilen am Programmende: erst Z hoch, dann zur Seite."),
            ("", "Maschinenkoordinaten: G53 G0 Z0 | G53 G0 X500 Y-200."),
            ("", "Im Nullpunkt (kürzerer Weg): G53 G0 Z0 | G0 X500 Y-200."),
            ("", "Heidenhain: L Z+0 R0 FMAX M91. Vorschub, Bögen, G28 und Spindel an lehnt FCam ab."),
            ("Plasma", "Fugenbreite, Schneidvorschub, Einstechhöhe, Schnitthöhe, Einstechzeit."),
            ("Kopie von", "Legt „Name“ als Kopie einer Maschine an, mit ihrem Werkzeugsatz."),
            ("Werkzeugsatz", "Panel „FCam Maschinen“, „Werkzeug dazu“: Werkzeuge im Magazin der Maschine."),
        ],
    },
    Topic {
        label: "Programm",
        intro: "Das Programm entsteht pro Aufspannung. FCam liest es zurück und vergleicht es mit dem Werkzeugweg, bevor es gespeichert wird. Spannmittel und Halter prüft FCam nicht.",
        bind: "/programm",
        rows: &[
            ("Programm schreiben", "Menü „Job“, Aktion „Programm schreiben“; ein Programm je Aufspannung."),
            ("Prüfung", "FCam liest jedes Programm zurück und vergleicht es mit dem Werkzeugweg."),
            ("", "Mit Maschine: auch Verfahrwege, Drehzahl, Vorschub und Leistung."),
            ("Einrichteblatt", "HTML-Seite zum Programm: Werkzeuge, Nullpunkt, Rohteil, Bearbeitungen, Zeiten."),
            ("Ablage", "Im Ordner „cam“; mit Programmordner der Maschine auch dort."),
            ("Steuerungen", "LinuxCNC, Centroid, Fanuc, GRBL, Heidenhain (Klartext), Mach3, Plasma, RS274, Sinumerik."),
            ("Preview sketch", "Creates/updates a saved toolpath snapshot. Recreate it after model, setup or tool changes."),
            ("Remove preview sketch", "In the Paths form: removes recorded previews of the given setup/operation; user sketches are kept."),
            ("Write program…", "Opens output for the selected row’s setup, including all its active operations."),
            ("FCam-Fenster", "Eigenes Programm: Baum der Jobs, Abtragssimulation, Bahnansicht, G-Code."),
            ("", "Es verbindet sich wie ein KI-Agent mit SolidCraft; das muss in den Einstellungen erlaubt sein."),
            ("Sicherheit", "FCam prüft vieles, aber nicht Spannmittel und Halter: Programm immer an der Maschine prüfen."),
        ],
    },
    Topic {
        label: "Panels",
        intro: "Die Panels zeigen Jobs, Werkzeuge und Maschinen und bleiben beim Ändern des Modells aktuell. Ein Doppelklick auf eine Zeile öffnet sie im passenden Dialog.",
        bind: "/panels",
        rows: &[
            ("FCam", "Jobs, Aufspannungen, Bearbeitungen und Werkzeuge des Modells."),
            ("", "Aktualisieren, Neuer Job, Bearbeiten, Hoch, Runter, Aus / Ein, Entfernen."),
            ("", "Zweite Leiste: neue Bearbeitung in der gewählten Aufspannung."),
            ("FCam Werkzeuge", "Werkzeuge von Jobs, Maschinen und Bibliothek, mit Filter."),
            ("FCam Maschinen", "Die Maschinenliste; „Werkzeug dazu“ füllt den Werkzeugsatz."),
            ("FCam Hilfe", "Diese Hilfe; Menü „FCam Hilfe“ öffnet sie wieder."),
            ("Doppelklick", "Öffnet die Zeile im passenden Formular."),
            ("Geschlossen?", "Menü „Übersicht“ öffnet die Panels wieder."),
        ],
    },
];

/// The cells of every tab.
pub(crate) fn cells() -> Vec<(String, Cell)> {
    let mut cells = Vec::new();
    for topic in TOPICS {
        for (i, (term, text)) in topic.rows.iter().enumerate() {
            let at = |key: &str| format!("{}/{i}/{key}", topic.bind);
            cells.push((at("id"), Cell::Text(format!("{}{i}", &topic.bind[1..]))));
            if !term.is_empty() {
                cells.push((at("term"), Cell::Text((*term).into())));
            }
            cells.push((at("text"), Cell::Text((*text).into())));
        }
    }
    cells
}

/// `about` ("FCam Hilfe"): opens the help panel, fills it, and names FCam, its version, entries
/// and posts as before.
pub(crate) fn show(host: &mut dyn Host, about: Value) -> Result<Value, EntryError> {
    host.show_panel(HELP_PANEL, true)?;
    host.clear_panel(HELP_PANEL)?;
    host.set_panel_cells(HELP_PANEL, cells())?;
    let mut about = about;
    about["help"] = json!(TOPICS.iter().map(|t| t.label).collect::<Vec<_>>());
    Ok(about)
}
