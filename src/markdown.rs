//! Small Markdown renderer: headings, lists, bold, code and links, which is all a short answer needs.
use eframe::egui::{self, Color32, FontFamily, FontId, TextFormat, text::LayoutJob};

pub const LINK: Color32 = Color32::from_rgb(130, 180, 255);
const CODE: Color32 = Color32::from_rgb(240, 190, 150);

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Style {
    Plain,
    Bold,
    Code,
    Link,
}

pub fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}

/// Splits one line into styled pieces. Unclosed markers stay visible as text.
pub fn inline(line: &str) -> Vec<(Style, String)> {
    let mut out: Vec<(Style, String)> = Vec::new();
    let mut plain = String::new();
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let hit = if let Some(r) = rest.strip_prefix("**") {
            r.find("**").filter(|&e| e > 0).map(|e| (Style::Bold, r[..e].to_string(), &r[e + 2..]))
        } else if let Some(r) = rest.strip_prefix('`') {
            r.find('`').filter(|&e| e > 0).map(|e| (Style::Code, r[..e].to_string(), &r[e + 1..]))
        } else if c == '[' {
            link(rest).map(|(text, _, r)| (Style::Link, text.to_string(), r))
        } else {
            None
        };
        match hit {
            Some((style, text, r)) => {
                if !plain.is_empty() {
                    out.push((Style::Plain, std::mem::take(&mut plain)));
                }
                out.push((style, text));
                rest = r;
            }
            None => {
                plain.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    if !plain.is_empty() {
        out.push((Style::Plain, plain));
    }
    out
}

/// Parses `[text](url)` at the start of `s`; brackets inside the URL are allowed when balanced.
fn link(s: &str) -> Option<(&str, &str, &str)> {
    let mid = s.find("](")?;
    let text = &s[1..mid];
    let url = &s[mid + 2..];
    if text.is_empty() || !url.starts_with("http") {
        return None;
    }
    let mut depth = 0;
    for (i, c) in url.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return Some((text, &url[..i], &url[i + 1..])),
            ')' => depth -= 1,
            c if c.is_whitespace() => return None,
            _ => {}
        }
    }
    None
}

/// All links of a message as (text, url), without duplicates.
pub fn links(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (i, _) in text.match_indices('[') {
        if let Some((label, url, _)) = link(&text[i..])
            && !out.iter().any(|(_, u)| u == url)
        {
            out.push((label.to_string(), url.to_string()));
        }
    }
    out
}

pub fn layout(text: &str, size: f32, color: Color32, width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    let mut in_code = false;
    let mut first = true;
    for line in text.trim().lines() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if !first {
            job.append("\n", 0.0, format(FontId::proportional(size), color));
        }
        first = false;
        if in_code {
            job.append(line, 0.0, format(FontId::monospace(size * 0.92), CODE));
            continue;
        }
        let trimmed = line.trim_start();
        let indent = (line.len() - trimmed.len()) as f32 * size * 0.3;
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            let title = trimmed[hashes..].trim().replace("**", "");
            job.append(&title, 0.0, format(FontId::new(size * 1.1, bold_family()), color));
            continue;
        }
        let body = match trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            Some(b) => {
                job.append("•  ", indent + size * 0.3, format(FontId::proportional(size), color));
                b
            }
            None => {
                job.append("", indent, format(FontId::proportional(size), color));
                trimmed
            }
        };
        for (style, piece) in inline(body) {
            let f = match style {
                Style::Plain => format(FontId::proportional(size), color),
                Style::Bold => format(FontId::new(size, bold_family()), color),
                Style::Code => format(FontId::monospace(size * 0.92), CODE),
                Style::Link => format(FontId::proportional(size), LINK),
            };
            job.append(&piece, 0.0, f);
        }
    }
    job
}

fn format(font_id: FontId, color: Color32) -> TextFormat {
    TextFormat { font_id, color, ..egui::TextFormat::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_are_split() {
        assert_eq!(
            inline("a **b** `c` [d](https://x.y/e_(f))!"),
            vec![
                (Style::Plain, "a ".into()),
                (Style::Bold, "b".into()),
                (Style::Plain, " ".into()),
                (Style::Code, "c".into()),
                (Style::Plain, " ".into()),
                (Style::Link, "d".into()),
                (Style::Plain, "!".into()),
            ]
        );
    }

    #[test]
    fn unclosed_markers_survive_streaming() {
        for s in ["**fett", "`code", "[text](https://x", "2 * 3 ** 4", "ä[ö", "****"] {
            let joined: String = inline(s).into_iter().map(|(_, t)| t).collect();
            assert_eq!(joined, s);
        }
    }

    #[test]
    fn links_are_unique() {
        let l = links("[a](https://a.de) und [b](https://a.de), [c](http://c.de)");
        assert_eq!(l.len(), 2);
    }

    #[test]
    fn layout_drops_markup() {
        let job = layout("# Titel\n- **eins**\n```\nlet x;\n```", 15.0, Color32::WHITE, 300.0);
        assert_eq!(job.text, "Titel\n•  eins\nlet x;");
    }
}
