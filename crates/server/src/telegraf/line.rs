//! Lecture du protocole de ligne InfluxDB, tel que Telegraf l'envoie :
//!
//! ```text
//! mesure,etiquette=valeur,autre=valeur champ=1.5,compteur=3i,actif=t,texte="a b" 1700000000000000000
//! ```
//!
//! Échappements : dans le nom de mesure, `\,` et `\ ` ; dans les clés et
//! valeurs d'étiquettes et les clés de champs, `\,`, `\=` et `\ ` ; dans une
//! chaîne de champ, `\"` et `\\`. Les champs entiers (`3i`), non signés (`3u`),
//! flottants et booléens (`t`, `true`, `F`…) sont lus ; les chaînes sont
//! reconnues pour être sautées (une série temporelle ne garde que des nombres).

/// Une valeur de champ.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldValue {
    Number(f64),
    Text,
}

/// Une ligne lue.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub measurement: String,
    pub tags: Vec<(String, String)>,
    pub fields: Vec<(String, FieldValue)>,
    /// Horodatage brut, dans la précision demandée ; `None` : maintenant.
    pub timestamp: Option<i64>,
}

/// Précision des horodatages (`?precision=`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Precision {
    Nanoseconds,
    Microseconds,
    Milliseconds,
    Seconds,
    Minutes,
    Hours,
}

impl Precision {
    /// Lit `n`/`ns`, `u`/`us`, `ms`, `s`, `m`, `h` (v1 et v2) ; absent : ns.
    pub fn parse(raw: Option<&str>) -> Option<Self> {
        Some(match raw.map(str::trim).unwrap_or("ns") {
            "" | "n" | "ns" => Self::Nanoseconds,
            "u" | "us" | "µ" | "µs" => Self::Microseconds,
            "ms" => Self::Milliseconds,
            "s" => Self::Seconds,
            "m" => Self::Minutes,
            "h" => Self::Hours,
            _ => return None,
        })
    }

    /// Horodatage en millisecondes ; `None` en cas de débordement.
    pub fn to_ms(self, raw: i64) -> Option<i64> {
        match self {
            Self::Nanoseconds => Some(raw / 1_000_000),
            Self::Microseconds => Some(raw / 1_000),
            Self::Milliseconds => Some(raw),
            Self::Seconds => raw.checked_mul(1_000),
            Self::Minutes => raw.checked_mul(60_000),
            Self::Hours => raw.checked_mul(3_600_000),
        }
    }
}

/// Découpe `input` au premier séparateur non échappé (et hors guillemets si
/// `quotes`) parmi `stops`. Renvoie (morceau, séparateur trouvé, reste).
fn split_unescaped<'a>(
    input: &'a str,
    stops: &[u8],
    quotes: bool,
) -> (&'a str, Option<u8>, &'a str) {
    let bytes = input.as_bytes();
    let mut index = 0;
    let mut quoted = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'\\' {
            index += 2;
            continue;
        }
        if quotes && byte == b'"' {
            quoted = !quoted;
        } else if !quoted && stops.contains(&byte) {
            return (&input[..index], Some(byte), &input[index + 1..]);
        }
        index += 1;
    }
    (&input[..input.len().min(bytes.len())], None, "")
}

/// Retire les barres d'échappement devant les caractères de `escaped`.
fn unescape(raw: &str, escaped: &[char]) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\'
            && let Some(&next) = chars.peek()
            && escaped.contains(&next)
        {
            out.push(next);
            chars.next();
            continue;
        }
        out.push(c);
    }
    out
}

const KEY_ESCAPES: &[char] = &[',', '=', ' ', '\\'];

fn field_value(raw: &str) -> Result<FieldValue, String> {
    if raw.is_empty() {
        return Err("a field has no value".into());
    }
    if raw.starts_with('"') {
        if raw.len() < 2 || !raw.ends_with('"') {
            return Err("unterminated string field".into());
        }
        return Ok(FieldValue::Text);
    }
    match raw {
        "t" | "T" | "true" | "True" | "TRUE" => return Ok(FieldValue::Number(1.0)),
        "f" | "F" | "false" | "False" | "FALSE" => return Ok(FieldValue::Number(0.0)),
        _ => {}
    }
    let (digits, integer) = match raw.strip_suffix('i').or_else(|| raw.strip_suffix('u')) {
        Some(digits) => (digits, true),
        None => (raw, false),
    };
    let value = if integer {
        digits
            .parse::<i128>()
            .map(|n| n as f64)
            .map_err(|_| format!("invalid integer \"{raw}\""))?
    } else {
        digits.parse::<f64>().map_err(|_| format!("invalid number \"{raw}\""))?
    };
    if !value.is_finite() {
        return Err(format!("non-finite number \"{raw}\""));
    }
    Ok(FieldValue::Number(value))
}

/// Lit une ligne non vide qui n'est pas un commentaire.
pub fn parse_line(line: &str) -> Result<Line, String> {
    // Mesure et étiquettes, jusqu'à la première espace non échappée.
    let (series, stop, rest) = split_unescaped(line, b" ", false);
    if stop.is_none() || rest.trim().is_empty() {
        return Err("missing fields".into());
    }
    let (measurement_raw, mut tag_stop, mut tags_rest) = split_unescaped(series, b",", false);
    let measurement = unescape(measurement_raw, &[',', ' ', '\\']);
    if measurement.is_empty() {
        return Err("missing measurement".into());
    }
    let mut tags = Vec::new();
    while tag_stop.is_some() {
        let (pair, next_stop, next_rest) = split_unescaped(tags_rest, b",", false);
        let (key, eq, value) = split_unescaped(pair, b"=", false);
        if eq.is_none() || key.is_empty() || value.is_empty() {
            return Err(format!("invalid tag \"{pair}\""));
        }
        tags.push((unescape(key, KEY_ESCAPES), unescape(value, KEY_ESCAPES)));
        tag_stop = next_stop;
        tags_rest = next_rest;
    }

    // Champs, jusqu'à l'espace qui précède l'horodatage (hors guillemets).
    let rest = rest.trim_start_matches(' ');
    let (fields_raw, ts_stop, ts_raw) = split_unescaped(rest, b" ", true);
    let mut fields = Vec::new();
    let mut remaining = fields_raw;
    loop {
        let (pair, next_stop, next_rest) = split_unescaped(remaining, b",", true);
        let (key, eq, value) = split_unescaped(pair, b"=", true);
        if eq.is_none() || key.is_empty() {
            return Err(format!("invalid field \"{pair}\""));
        }
        fields.push((unescape(key, KEY_ESCAPES), field_value(value)?));
        if next_stop.is_none() {
            break;
        }
        remaining = next_rest;
    }
    let timestamp = match ts_stop.map(|_| ts_raw.trim()) {
        None | Some("") => None,
        Some(raw) => Some(raw.parse::<i64>().map_err(|_| format!("invalid timestamp \"{raw}\""))?),
    };
    Ok(Line { measurement, tags, fields, timestamp })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(line: &Line, key: &str) -> f64 {
        match line.fields.iter().find(|(k, _)| k == key).map(|(_, v)| v) {
            Some(FieldValue::Number(n)) => *n,
            other => panic!("{key}: {other:?}"),
        }
    }

    #[test]
    fn ligne_complete() {
        let line = parse_line(
            "cpu,cpu=cpu-total,host=web01 usage_idle=98.5,usage_user=1i 1700000000000000000",
        )
        .unwrap();
        assert_eq!(line.measurement, "cpu");
        assert_eq!(
            line.tags,
            vec![("cpu".into(), "cpu-total".into()), ("host".into(), "web01".into())]
        );
        assert_eq!(num(&line, "usage_idle"), 98.5);
        assert_eq!(num(&line, "usage_user"), 1.0);
        assert_eq!(line.timestamp, Some(1_700_000_000_000_000_000));
    }

    #[test]
    fn echappements_et_chaines() {
        let line = parse_line(
            r#"my\ disk,path=/mnt/a\ b,label=x\,y used=1u,status="ok, really = yes",up=t"#,
        )
        .unwrap();
        assert_eq!(line.measurement, "my disk");
        assert_eq!(line.tags[0].1, "/mnt/a b");
        assert_eq!(line.tags[1].1, "x,y");
        assert_eq!(line.fields[1].1, FieldValue::Text);
        assert_eq!(num(&line, "up"), 1.0);
        assert_eq!(line.timestamp, None);
    }

    #[test]
    fn chaine_avec_espace_puis_horodatage() {
        let line = parse_line(r#"m msg="a \"b\" c",v=2 1700000000"#).unwrap();
        assert_eq!(num(&line, "v"), 2.0);
        assert_eq!(line.timestamp, Some(1_700_000_000));
    }

    #[test]
    fn lignes_refusees() {
        for bad in [
            "cpu",
            "cpu ",
            ",host=a v=1",
            "cpu,host v=1",
            "cpu v=",
            "cpu v=abc",
            "cpu v=1 notatime",
            "cpu =1",
        ] {
            assert!(parse_line(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn precisions() {
        assert_eq!(Precision::parse(None).unwrap().to_ms(1_000_000_000), Some(1_000));
        assert_eq!(Precision::parse(Some("s")).unwrap().to_ms(2), Some(2_000));
        assert_eq!(Precision::parse(Some("us")).unwrap().to_ms(5_000), Some(5));
        assert!(Precision::parse(Some("weeks")).is_none());
    }
}
