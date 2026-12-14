//! Sélecteurs de zone d'une page surveillée (`content_selector` de la sonde
//! HTTP), tels qu'un utilisateur les saisit.
#![no_main]

use dumbmonit_collectors::page_text::zones::Selector;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &str| {
    let _ = Selector::parse_list(input);
});
