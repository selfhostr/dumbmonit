//! Placeholders : le SQL s'écrit avec `?` ou `?N` (syntaxe SQLite), que
//! PostgreSQL ne comprend pas ; il attend `$N`. La réécriture se fait une fois
//! par texte de requête puis se garde en cache.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

/// Au-delà de ce nombre de textes distincts, le cache repart de zéro : les
/// requêtes construites à la volée (listes `IN` de longueur variable) ne
/// doivent pas le faire grossir sans fin.
const CACHE_LIMIT: usize = 4096;

static CACHE: LazyLock<Mutex<HashMap<Box<str>, Arc<str>>>> = LazyLock::new(Mutex::default);

/// Texte de `sql` pour PostgreSQL, tiré du cache ou réécrit puis mis en cache.
pub fn postgres_sql(sql: &str) -> Arc<str> {
    let mut cache = CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(rewritten) = cache.get(sql) {
        return Arc::clone(rewritten);
    }
    if cache.len() >= CACHE_LIMIT {
        cache.clear();
    }
    let rewritten: Arc<str> = Arc::from(rewrite_placeholders(sql).as_ref());
    cache.insert(Box::from(sql), Arc::clone(&rewritten));
    rewritten
}

/// Remplace les placeholders `?` et `?N` par `$N`, hors des chaînes, des
/// identifiants entre guillemets et des commentaires.
///
/// La numérotation suit celle de SQLite : `?N` prend le numéro `N`, un `?` nu
/// prend le plus grand numéro déjà attribué plus un. Le texte est rendu tel quel
/// s'il ne contient aucun placeholder.
pub fn rewrite_placeholders(sql: &str) -> Cow<'_, str> {
    if !sql.contains('?') {
        return Cow::Borrowed(sql);
    }
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len() + 8);
    let mut highest = 0u32;
    let mut copied = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            quote @ (b'\'' | b'"' | b'`') => i = skip_quoted(bytes, i, quote),
            b'-' if bytes.get(i + 1) == Some(&b'-') => {
                i = bytes[i..].iter().position(|&b| b == b'\n').map_or(bytes.len(), |n| i + n);
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i = sql[i + 2..].find("*/").map_or(bytes.len(), |n| i + 2 + n + 2);
            }
            b'?' => {
                let digits = bytes[i + 1..].iter().take_while(|b| b.is_ascii_digit()).count();
                let number = match sql[i + 1..i + 1 + digits].parse::<u32>() {
                    Ok(explicit) => explicit,
                    Err(_) => highest + 1,
                };
                highest = highest.max(number);
                out.push_str(&sql[copied..i]);
                out.push('$');
                out.push_str(&number.to_string());
                i += 1 + digits;
                copied = i;
            }
            _ => i += 1,
        }
    }
    if copied == 0 {
        return Cow::Borrowed(sql);
    }
    out.push_str(&sql[copied..]);
    Cow::Owned(out)
}

/// Position qui suit la chaîne (ou l'identifiant) ouverte en `start` par
/// `quote` ; un guillemet doublé reste dans la chaîne.
fn skip_quoted(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == quote {
            if bytes.get(i + 1) == Some(&quote) {
                i += 2;
                continue;
            }
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}
