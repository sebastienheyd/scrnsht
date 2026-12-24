//! Translation of the user interface.
//!
//! English strings are the source. The French catalogue is compiled into the
//! binary, so the single downloaded executable needs no extra files.

use std::sync::OnceLock;

/// French translation of each English user interface string.
const FR: &[(&str, &str)] = &[
    // Tools
    ("Select", "Sélection"),
    ("Line", "Ligne"),
    ("Arrow", "Flèche"),
    ("Dimension", "Cote"),
    ("Pen", "Crayon"),
    ("Text", "Texte"),
    ("Highlighter", "Surligneur"),
    // Colours and stroke widths
    ("Red", "Rouge"),
    ("Yellow", "Jaune"),
    ("Green", "Vert"),
    ("Blue", "Bleu"),
    ("White", "Blanc"),
    ("Black", "Noir"),
    ("Thin", "Fin"),
    ("Medium", "Moyen"),
    ("Thick", "Épais"),
    // Context menu
    ("Edit Text", "Éditer le texte"),
    ("Move", "Déplacer"),
    ("Modify", "Modifier"),
    ("Delete", "Supprimer"),
    ("Colour", "Couleur"),
    ("Stroke width", "Épaisseur"),
    // Buttons and dialogs
    ("Undo (Ctrl+Z)", "Annuler (Ctrl+Z)"),
    ("Redo (Ctrl+Shift+Z)", "Refaire (Ctrl+Maj+Z)"),
    ("Save As…", "Enregistrer sous…"),
    ("Copy", "Copier"),
    ("Save", "Enregistrer"),
    ("Close without saving?", "Fermer sans enregistrer ?"),
    (
        "The annotations will be lost.",
        "Les annotations seront perdues.",
    ),
    ("Cancel", "Annuler"),
    ("Close", "Fermer"),
    // Notifications and errors
    ("Screenshot saved", "Capture enregistrée"),
    ("Screenshot failed", "Capture impossible"),
    ("Copy failed", "Copie impossible"),
    ("Save failed", "Enregistrement impossible"),
    ("rendering failed: {}", "rendu impossible : {}"),
    ("unreadable image: {}", "image illisible : {}"),
    ("not a local location", "emplacement non local"),
    ("{} already exists", "{} existe déjà"),
    ("{}: {}", "{} : {}"),
    (
        "screenshot portal unreachable: {}",
        "portail de capture injoignable : {}",
    ),
    (
        "the screenshot portal reported an error",
        "le portail de capture a signalé une erreur",
    ),
    (
        "the portal returned no image",
        "le portail n'a renvoyé aucune image",
    ),
];

/// Whether the preferred user interface language is French.
fn prefers_french<S: AsRef<str>>(languages: &[S]) -> bool {
    languages
        .first()
        .is_some_and(|lang| lang.as_ref().split(['_', '.', '@']).next() == Some("fr"))
}

/// Translation of `msgid`, or `msgid` itself when there is none.
fn translate(msgid: &'static str, french: bool) -> &'static str {
    if !french {
        return msgid;
    }
    FR.iter()
        .find(|(en, _)| *en == msgid)
        .map_or(msgid, |(_, fr)| fr)
}

fn french() -> bool {
    static FRENCH: OnceLock<bool> = OnceLock::new();
    *FRENCH.get_or_init(|| prefers_french(&gtk::glib::language_names()))
}

/// Translates a user interface string.
pub fn tr(msgid: &'static str) -> &'static str {
    translate(msgid, french())
}

/// Translates a template, then replaces each `{}` with the next argument.
pub fn trf(msgid: &'static str, args: &[&str]) -> String {
    fill(tr(msgid), args)
}

fn fill(template: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut args = args.iter();
    let mut parts = template.split("{}");
    if let Some(first) = parts.next() {
        out.push_str(first);
    }
    for part in parts {
        out.push_str(args.next().copied().unwrap_or("{}"));
        out.push_str(part);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn french_follows_the_first_preferred_language() {
        assert!(prefers_french(&["fr_FR.UTF-8", "fr_FR", "fr", "C"]));
        assert!(prefers_french(&["fr", "en", "C"]));
        assert!(!prefers_french(&["en_US.UTF-8", "fr", "C"]));
        assert!(!prefers_french(&["C"]));
        assert!(!prefers_french::<&str>(&[]));
    }

    #[test]
    fn translates_known_strings_in_french_only() {
        assert_eq!(translate("Save As…", true), "Enregistrer sous…");
        assert_eq!(translate("Save As…", false), "Save As…");
        assert_eq!(
            translate("Redo (Ctrl+Shift+Z)", true),
            "Refaire (Ctrl+Maj+Z)"
        );
    }

    #[test]
    fn unknown_strings_stay_in_english() {
        assert_eq!(translate("Rectangle", true), "Rectangle");
    }

    #[test]
    fn templates_take_their_arguments_in_order() {
        assert_eq!(fill("{} : {}", &["a", "b"]), "a : b");
        assert_eq!(fill("{} existe déjà", &["/x.png"]), "/x.png existe déjà");
    }

    #[test]
    fn catalogue_has_no_duplicate_or_empty_entry() {
        for (i, (en, fr)) in FR.iter().enumerate() {
            assert!(!fr.is_empty(), "{en}");
            assert!(FR[i + 1..].iter().all(|(other, _)| other != en), "{en}");
        }
    }
}
