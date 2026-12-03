//! What a harness login prints without a terminal: strip the escapes, then
//! find the sign-in URL, a device code, and a "paste the code" prompt.

/// Drop CSI (colors), OSC (hyperlinks, titles) and other escape sequences.
pub(super) fn strip_ansi(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for c in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' {
                        chars.next_if_eq(&'\\');
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The first `https://` URL in already-stripped text.
pub(super) fn find_url(text: &str) -> Option<String> {
    let start = text.find("https://")?;
    let url: String = text[start..]
        .chars()
        .take_while(|c| !c.is_whitespace() && !c.is_control())
        .collect();
    // A URL still being printed has no host yet; wait for more output.
    (url.len() > "https://".len()).then_some(url)
}

/// A one-time device code such as `H5YV-XK8JQ`: two upper-case/digit groups
/// joined by a hyphen, standing alone, at least one digit.
pub(super) fn find_code(text: &str) -> Option<String> {
    text.split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_ascii_alphanumeric()))
        .find(|word| {
            let mut groups = word.split('-');
            let (Some(a), Some(b), None) = (groups.next(), groups.next(), groups.next()) else {
                return false;
            };
            let group = |g: &str| {
                (4..=8).contains(&g.len())
                    && g.chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            };
            group(a) && group(b) && word.chars().any(|c| c.is_ascii_digit())
        })
        .map(str::to_owned)
}

/// Whether the CLI is waiting for a code pasted back to it.
pub(super) fn wants_paste(text: &str) -> bool {
    text.to_ascii_lowercase().contains("paste code here")
}
