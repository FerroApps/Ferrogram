//! Spanish output after `set_lang`. Its own test binary, with a single test,
//! so the process-wide language cannot leak into other tests.

use ferrogram::i18n::{Lang, set_lang, tr, trf};

#[test]
fn spanish_strings_and_placeholders_follow_the_language() {
    set_lang(Lang::Es);
    assert_eq!(tr("Settings"), "Ajustes");
    assert_eq!(tr("Chats"), "Chats");
    let n = 3;
    assert_eq!(trf(tr("{count} members"), &[("count", &n)]), "3 miembros");
    assert_eq!(tr("not in the catalog"), "not in the catalog");
    set_lang(Lang::En);
    assert_eq!(tr("Settings"), "Settings");
}
