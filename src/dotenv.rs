//! Reading and writing `.env` files.

use zeroize::Zeroizing;

pub type Value = Zeroizing<String>;

pub fn is_valid_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Parses variables in file order. A repeated name keeps its last value, as it
/// would when loaded. `$VAR` references are kept as written.
pub fn parse(text: &str) -> Result<Vec<(String, Value)>, String> {
    let text = text.trim_start_matches('\u{feff}');
    let mut vars: Vec<(String, Value)> = Vec::new();
    let mut rest = text;
    let mut line = 1;
    while !rest.is_empty() {
        let end = rest.find('\n').unwrap_or(rest.len());
        let current = rest[..end].trim();
        if current.is_empty() || current.starts_with('#') {
            rest = rest.get(end + 1..).unwrap_or("");
            line += 1;
            continue;
        }
        let fail = |why: &str| Err(format!("Line {line}: {why}."));
        let Some(equals) = rest[..end].find('=') else {
            return fail("expected NAME=value");
        };
        let name = rest[..equals].trim();
        let name = name.strip_prefix("export ").unwrap_or(name).trim();
        // Dots and dashes aren't valid in shells but do appear in the wild.
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
        {
            return fail("the variable name isn't valid");
        }

        let after = rest[equals + 1..].trim_start_matches([' ', '\t']);
        let (value, used) = match after.chars().next() {
            Some(quote @ ('"' | '\'')) => match quoted(&after[1..], quote) {
                Some((value, used)) => (value, used + 1),
                None => return fail("the quoted value never ends"),
            },
            _ => {
                let end = after.find('\n').unwrap_or(after.len());
                let raw = &after[..end];
                // A comment needs a space before it; `a#b` is a value.
                let cut = raw
                    .char_indices()
                    .find(|&(i, c)| c == '#' && (i == 0 || raw[..i].ends_with([' ', '\t'])))
                    .map_or(raw.len(), |(i, _)| i);
                (Zeroizing::new(raw[..cut].trim().to_owned()), end)
            }
        };
        let tail = &after[used..];
        let end = tail.find('\n').unwrap_or(tail.len());
        let leftover = tail[..end].trim();
        if !leftover.is_empty() && !leftover.starts_with('#') {
            return fail("unexpected text after the closing quote");
        }
        let next = tail.get(end + 1..).unwrap_or("");
        line += rest[..rest.len() - next.len()].matches('\n').count();
        rest = next;

        vars.retain(|(existing, _)| existing != name);
        vars.push((name.to_owned(), value));
    }
    Ok(vars)
}

/// Reads up to the closing quote, returning the value and the bytes consumed.
fn quoted(text: &str, quote: char) -> Option<(Value, usize)> {
    let mut value = Zeroizing::new(String::new());
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            _ if c == quote => return Some((value, at + 1)),
            '\\' if quote == '"' => match chars.next()?.1 {
                'n' => value.push('\n'),
                'r' => value.push('\r'),
                't' => value.push('\t'),
                c @ ('"' | '\\' | '$' | '`') => value.push(c),
                c => value.extend(['\\', c]),
            },
            _ => value.push(c),
        }
    }
    None
}

/// Writes one variable, quoting only when needed.
pub fn write(out: &mut String, name: &str, value: &str) {
    out.push_str(name);
    out.push('=');
    let plain = |c: char| c.is_ascii_alphanumeric() || "_-./:@+=,%?&~".contains(c);
    if value.chars().all(plain) {
        out.push_str(value);
    } else if !value.contains(['\'', '\n', '\r', '\\']) {
        // Single quotes stop loaders from expanding `$`.
        out.push('\'');
        out.push_str(value);
        out.push('\'');
    } else {
        out.push('"');
        for c in value.chars() {
            match c {
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '"' | '\\' | '$' | '`' => out.extend(['\\', c]),
                c => out.push(c),
            }
        }
        out.push('"');
    }
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(text: &str) -> Vec<(String, String)> {
        parse(text)
            .unwrap()
            .into_iter()
            .map(|(n, v)| (n, v.to_string()))
            .collect()
    }

    #[test]
    fn reads_common_syntax() {
        let text = "\u{feff}# comment\r\nA=1\r\nexport B = two words # note\nC=a#b\nD='$raw # x' # c\n\
                    E=\"line\\nbreak \\\"q\\\"\"\nF=\nG=\"real\nnewline\"\nURL=postgres://u:p@h/db?a=b\nA=last";
        let expected = [
            ("B", "two words"),
            ("C", "a#b"),
            ("D", "$raw # x"),
            ("E", "line\nbreak \"q\""),
            ("F", ""),
            ("G", "real\nnewline"),
            ("URL", "postgres://u:p@h/db?a=b"),
            ("A", "last"),
        ];
        let expected = expected.map(|(n, v)| (n.to_owned(), v.to_owned()));
        assert_eq!(pairs(text), expected);
    }

    #[test]
    fn reports_the_line_of_an_error() {
        assert!(
            parse("A=\"x\ny\"\n\noops")
                .unwrap_err()
                .starts_with("Line 4:")
        );
        assert!(parse("A=\"never ends").is_err());
        assert!(parse("A=\"x\" y").is_err());
        assert!(parse("a b=1").is_err());
    }

    #[test]
    fn round_trips_awkward_values() {
        let values = [
            "",
            "plain",
            " padded ",
            "a#b",
            "it's",
            "say \"hi\"",
            "$HOME `id`",
            "back\\slash\\n",
            "-----BEGIN KEY-----\nabc==\r\n-----END KEY-----\n",
            "it's $5 \\ \"x\"",
            "ünï",
        ];
        let mut text = String::new();
        for (i, value) in values.iter().enumerate() {
            write(&mut text, &format!("V{i}"), value);
        }
        let read: Vec<_> = pairs(&text).into_iter().map(|(_, v)| v).collect();
        assert_eq!(read, values);
    }
}
