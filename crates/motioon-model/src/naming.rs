//! Names made from other names: ids that are not taken yet, names for files and ids made
//! from what a person typed, and text folded for matching.

/// `base` when it is free, otherwise the first of `base-2`, `base-3`, … that is not `taken`.
pub fn unique_id(base: &str, taken: impl Fn(&str) -> bool) -> String {
    unique_id_joined(base, "-", taken)
}

/// [`unique_id`] with the number joined to `base` by `separator` (`""` gives `color2`).
pub fn unique_id_joined(base: &str, separator: &str, taken: impl Fn(&str) -> bool) -> String {
    if taken(base) {
        numbered(base, separator, taken)
    } else {
        base.to_string()
    }
}

/// The first of `base-2`, `base-3`, … that is not `taken` (`base` itself is never returned:
/// for a copy of something called `base`).
pub fn numbered_id(base: &str, taken: impl Fn(&str) -> bool) -> String {
    numbered(base, "-", taken)
}

fn numbered(base: &str, separator: &str, taken: impl Fn(&str) -> bool) -> String {
    (2..)
        .map(|n| format!("{base}{separator}{n}"))
        .find(|id| !taken(id))
        .expect("infinite sequence")
}

/// What [`slug`] keeps of a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlugStyle {
    /// An id: lower-case ASCII letters and digits, with Turkish and accented letters folded
    /// to plain ones ("Rozet yazısı" → "rozet-yazisi"). What document and workspace ids accept.
    Id,
    /// A folder or file named after what a person called it (a project, a workspace, a media
    /// file): any letter or digit, in lower case ("Işık Teaser!" → "işık-teaser").
    Name,
    /// An exported file: any letter or digit in its own case, and `_` ("Demo (final)" →
    /// "Demo-final").
    Export,
}

/// A name made of the letters and digits of `name`, everything else turned into single `-`
/// between them; `fallback` when nothing is left.
pub fn slug(name: &str, style: SlugStyle, fallback: &str) -> String {
    let text = match style {
        SlugStyle::Id => fold(name),
        SlugStyle::Name => name.to_string(),
        SlugStyle::Export => name.to_string(),
    };
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let kept = match style {
            SlugStyle::Id => c.is_ascii_alphanumeric(),
            SlugStyle::Name => c.is_alphanumeric(),
            SlugStyle::Export => c.is_alphanumeric() || c == '_',
        };
        if kept {
            match style {
                SlugStyle::Name => out.extend(c.to_lowercase()),
                _ => out.push(c),
            }
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        fallback.to_string()
    } else {
        out.to_string()
    }
}

/// The upper case of a letter in a text of `language` (a BCP 47 code like "tr-TR", or none):
/// Unicode's, except that Turkish and Azerbaijani upper-case the dotted `i` as `İ` and the
/// dotless `ı` as `I`. One letter may become more (`ß` → `SS`); a caller that must keep
/// each letter's place takes only a same-size single one.
pub fn upper(c: char, language: Option<&str>) -> impl Iterator<Item = char> {
    let turkic = language.is_some_and(|l| l.starts_with("tr") || l.starts_with("az"));
    let own = match c {
        'i' if turkic => Some('İ'),
        'ı' if turkic => Some('I'),
        _ => None,
    };
    let unicode = own.is_none().then(|| c.to_uppercase());
    own.into_iter().chain(unicode.into_iter().flatten())
}

/// Lower case, with Turkish letters and accents folded to plain ones, for matching what a
/// person types ("Işık" → "isik", "kalımba" = "kalimba").
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let mapped = match c {
            'ı' | 'İ' | 'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => 'i',
            'ş' | 'Ş' => 's',
            'ğ' | 'Ğ' => 'g',
            'ü' | 'Ü' | 'ú' | 'ù' | 'û' | 'Ú' | 'Ù' | 'Û' => 'u',
            'ö' | 'Ö' | 'ó' | 'ò' | 'ô' | 'õ' | 'Ó' | 'Ò' | 'Ô' | 'Õ' => 'o',
            'ç' | 'Ç' => 'c',
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' => {
                'a'
            }
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'e',
            'ñ' | 'Ñ' => 'n',
            // Combining marks (decomposed accents) are dropped.
            '\u{0300}'..='\u{036f}' => continue,
            c => {
                out.extend(c.to_lowercase());
                continue;
            }
        };
        out.push(mapped);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upper_case_follows_the_language_of_the_text() {
        let up = |word: &str, language: Option<&str>| -> String {
            word.chars().flat_map(|c| upper(c, language)).collect()
        };
        assert_eq!(up("istanbul ılık", Some("tr-TR")), "İSTANBUL ILIK");
        assert_eq!(up("istanbul ılık", Some("en")), "ISTANBUL ILIK");
        assert_eq!(up("istanbul", None), "ISTANBUL");
        assert_eq!(up("straße", None), "STRASSE");
    }

    #[test]
    fn a_taken_id_gets_the_first_free_number() {
        let taken = ["title", "title-2"];
        assert_eq!(unique_id("logo", |id| taken.contains(&id)), "logo");
        assert_eq!(unique_id("title", |id| taken.contains(&id)), "title-3");
        assert_eq!(numbered_id("logo", |id| taken.contains(&id)), "logo-2");
        assert_eq!(
            unique_id_joined("title", "", |id| taken.contains(&id)),
            "title2"
        );
    }

    #[test]
    fn an_id_slug_folds_turkish_letters_to_ascii() {
        assert_eq!(slug("Rozet yazısı", SlugStyle::Id, "x"), "rozet-yazisi");
        assert_eq!(slug("İŞ ÇĞÖÜ", SlugStyle::Id, "x"), "is-cgou");
        assert_eq!(slug("Başlık 2", SlugStyle::Id, "x"), "baslik-2");
        assert_eq!(slug("Demo (final)", SlugStyle::Id, "x"), "demo-final");
        assert_eq!(slug("日本", SlugStyle::Id, "layer"), "layer");
    }

    #[test]
    fn a_name_slug_keeps_every_letter_in_lower_case() {
        assert_eq!(
            slug("Launch teaser!", SlugStyle::Name, "untitled"),
            "launch-teaser"
        );
        assert_eq!(slug("  Işık_2 ", SlugStyle::Name, "untitled"), "işık-2");
        assert_eq!(slug("日本", SlugStyle::Name, "untitled"), "日本");
        assert_eq!(slug("!!", SlugStyle::Name, "untitled"), "untitled");
    }

    #[test]
    fn an_export_slug_keeps_case_and_underscores() {
        assert_eq!(
            slug("Hello motioon", SlugStyle::Export, "motioon"),
            "Hello-motioon"
        );
        assert_eq!(
            slug("Demo (final)", SlugStyle::Export, "motioon"),
            "Demo-final"
        );
        assert_eq!(slug("a_b--c", SlugStyle::Export, "motioon"), "a_b-c");
        assert_eq!(slug(" ", SlugStyle::Export, "motioon"), "motioon");
    }

    #[test]
    fn folding_drops_accents_and_turkish_dots() {
        assert_eq!(fold("Işık"), "isik");
        assert_eq!(fold("Kalımba ÇAN"), "kalimba can");
        assert_eq!(fold("cafe\u{0301}"), "cafe");
        assert_eq!(fold("IŞIK Çiçek Öğün"), "isik cicek ogun");
        assert_eq!(fold("İstanbul"), "istanbul");
        assert_eq!(fold("Café Ñandú"), "cafe nandu");
    }
}
