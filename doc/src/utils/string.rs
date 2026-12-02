/// Convert snake_case to lowerCamelCase
pub fn snake_case_to_lower_camel(snake_str: &str) -> String {
    let mut parts = snake_str.split('_');
    let first = parts.next().unwrap_or("");
    let rest: String = parts
        .map(|s| {
            let mut c = s.chars();
            match c.next() {
                None => String::new(),
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            }
        })
        .collect();
    format!("{}{}", first, rest)
}

/// Strip function argument types for mem_transmute
///
/// Transforms "mut dom: AzDom, event: AzEventFilter" to "transmute(dom), transmute(event)"
pub fn strip_fn_arg_types_mem_transmute(arg_list: &str) -> String {
    if arg_list.is_empty() {
        return String::new();
    }

    let mut result = String::new();

    for item in arg_list.split(',') {
        let parts: Vec<&str> = item.split(':').collect();
        if !parts.is_empty() {
            let part_a = parts[0].trim();
            // If the part starts with mut, strip it
            let part_a = part_a.strip_prefix("mut ").unwrap_or(part_a);
            result.push_str(&format!("transmute({}), ", part_a));
        }
    }

    // Remove trailing ", " if it exists
    if !result.is_empty() {
        result.truncate(result.len() - 2);
    }

    result
}

/// Strip function argument types
///
/// Transforms "mut dom: AzDom, event: AzEventFilter" to "_: AzDom, _: AzEventFilter"
pub fn strip_fn_arg_types(arg_list: &str) -> String {
    if arg_list.is_empty() {
        return String::new();
    }

    let mut result = String::new();

    for item in arg_list.split(',') {
        let parts: Vec<&str> = item.split(':').collect();
        if parts.len() > 1 {
            let part_b = parts[1].trim();
            result.push_str(&format!("_: {}, ", part_b));
        }
    }

    // Remove trailing ", " if it exists
    if !result.is_empty() {
        result.truncate(result.len() - 2);
    }

    result
}

/// Format a docstring for HTML
pub fn format_doc(docstring: &str) -> String {
    let mut newdoc = docstring.replace('<', "&lt;").replace('>', "&gt;");

    // Remove code block markers entirely (```rust, ```python, ```, etc.)
    // These are handled at the line level in split_doc_paragraphs
    newdoc = newdoc
        .replace("```rust", "")
        .replace("```python", "")
        .replace("```c", "")
        .replace("```cpp", "")
        .replace("```json", "")
        .replace("```", "");

    // Replace inline code marks
    let mut processed = String::new();
    let parts: Vec<&str> = newdoc.split('`').collect();

    for (i, part) in parts.iter().enumerate() {
        if i % 2 == 0 {
            processed.push_str(part);
        } else {
            processed.push_str(&format!("<code>{}</code>", part));
        }
    }

    // Replace bold marks
    let mut final_doc = String::new();
    let parts: Vec<&str> = processed.split("**").collect();

    for (i, part) in parts.iter().enumerate() {
        if i % 2 == 0 {
            final_doc.push_str(part);
        } else {
            final_doc.push_str(&format!("<strong>{}</strong>", part));
        }
    }

    final_doc.replace("\r\n", "<br/>")
}

/// Join documentation lines into a single string for display
pub fn join_doc_lines(doc_lines: &[String]) -> String {
    doc_lines.join(" ")
}

/// Split doc lines into paragraphs on blank lines, dropping ``` fences and
/// the code lines between them.
fn split_doc_paragraphs(doc_lines: &[String]) -> Vec<Vec<String>> {
    let mut in_code_block = false;
    let mut paragraphs = Vec::new();
    let mut current = Vec::new();

    for line in doc_lines {
        let trimmed = line.trim();

        if trimmed.starts_with("```") {
            in_code_block = !in_code_block;
            continue;
        }
        if in_code_block {
            continue;
        }

        if trimmed.is_empty() {
            if !current.is_empty() {
                paragraphs.push(std::mem::take(&mut current));
            }
        } else {
            current.push(line.clone());
        }
    }
    if !current.is_empty() {
        paragraphs.push(current);
    }

    paragraphs
}

fn format_doc_paragraph(lines: &[String]) -> String {
    lines
        .iter()
        .map(|l| format_doc(l))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A one-line `# Heading` / `## Heading` markdown paragraph, split into its
/// text (with the leading `#`s and space stripped).
///
/// Rustdoc headings always sit on their own line surrounded by blank lines,
/// so a paragraph produced by `split_doc_paragraphs` is a heading exactly
/// when it has one line starting with `#`.
fn as_markdown_heading(paragraph: &[String]) -> Option<&str> {
    let [line] = paragraph else { return None };
    let trimmed = line.trim();
    let text = trimmed.trim_start_matches('#');
    if text.len() == trimmed.len() {
        return None; // no leading '#' at all
    }
    Some(text.trim_start())
}

fn is_ordered_item(trimmed: &str) -> Option<&str> {
    let digits_end = trimmed.find(|c: char| !c.is_ascii_digit())?;
    if digits_end == 0 {
        return None;
    }
    let rest = &trimmed[digits_end..];
    rest.strip_prefix(". ").map(str::trim_start)
}

fn is_bullet_item(trimmed: &str) -> Option<&str> {
    trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .map(str::trim_start)
}

fn as_line_heading(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    let hashes = trimmed.chars().take_while(|&c| c == '#').count();
    if hashes == 0 {
        return None;
    }
    let after = &trimmed[hashes..];
    if after.starts_with(' ') || after.is_empty() {
        Some(after.trim_start())
    } else {
        None
    }
}

/// Render one paragraph: splits headings, prose, unordered bullet lists (`- ` / `* `),
/// and ordered lists (`1. `) into semantic `<p>`, `<ul>`, and `<ol>` elements (never tables).
fn render_doc_paragraph(css_class: &str, paragraph: &[String]) -> String {
    if let Some(heading) = as_markdown_heading(paragraph) {
        return format!(
            "<p class=\"{css_class} doc doc-heading\"><strong>{}</strong></p>",
            format_doc(heading)
        );
    }

    enum ListKind {
        None,
        Unordered,
        Ordered,
    }

    let mut out = String::new();
    let mut prose_lines: Vec<String> = Vec::new();
    let mut list_items: Vec<String> = Vec::new();
    let mut list_kind = ListKind::None;

    let flush_prose = |out: &mut String, prose: &mut Vec<String>| {
        if !prose.is_empty() {
            out.push_str(&format!(
                "<p class=\"{css_class} doc\">{}</p>",
                format_doc_paragraph(prose)
            ));
            prose.clear();
        }
    };

    let flush_list = |out: &mut String, items: &mut Vec<String>, kind: &mut ListKind| {
        if !items.is_empty() {
            let tag = match kind {
                ListKind::Ordered => "ol",
                _ => "ul",
            };
            out.push_str(&format!("<{tag} class=\"{css_class} doc-list\">"));
            for item in items.iter() {
                out.push_str(&format!("<li>{}</li>", format_doc(item)));
            }
            out.push_str(&format!("</{tag}>"));
            items.clear();
        }
        *kind = ListKind::None;
    };

    for line in paragraph {
        let trimmed = line.trim();
        if let Some(heading) = as_line_heading(line) {
            flush_prose(&mut out, &mut prose_lines);
            flush_list(&mut out, &mut list_items, &mut list_kind);
            if !heading.is_empty() {
                out.push_str(&format!(
                    "<p class=\"{css_class} doc doc-heading\"><strong>{}</strong></p>",
                    format_doc(heading)
                ));
            }
        } else if let Some(body) = is_bullet_item(trimmed) {
            flush_prose(&mut out, &mut prose_lines);
            if !matches!(list_kind, ListKind::Unordered) {
                flush_list(&mut out, &mut list_items, &mut list_kind);
                list_kind = ListKind::Unordered;
            }
            list_items.push(body.to_string());
        } else if let Some(body) = is_ordered_item(trimmed) {
            flush_prose(&mut out, &mut prose_lines);
            if !matches!(list_kind, ListKind::Ordered) {
                flush_list(&mut out, &mut list_items, &mut list_kind);
                list_kind = ListKind::Ordered;
            }
            list_items.push(body.to_string());
        } else if !matches!(list_kind, ListKind::None) {
            if let Some(last) = list_items.last_mut() {
                if !last.is_empty() {
                    last.push(' ');
                }
                last.push_str(trimmed);
            }
        } else {
            prose_lines.push(line.clone());
        }
    }

    flush_prose(&mut out, &mut prose_lines);
    flush_list(&mut out, &mut list_items, &mut list_kind);
    out
}

/// Render a doc comment as a self-contained block: a `<div>` that separates
/// it visually from the surrounding page, with only the first paragraph
/// shown - the rest, if any, sits collapsed behind a `<details>` toggle so a
/// long warning doesn't push the whole API page down.
pub fn render_doc_block(css_class: &str, doc_lines: &[String]) -> String {
    let paragraphs = split_doc_paragraphs(doc_lines);
    let Some((first, rest)) = paragraphs.split_first() else {
        return String::new();
    };

    let mut out = format!("<div class=\"{css_class} doc-block\">");
    out.push_str(&render_doc_paragraph(css_class, first));
    if !rest.is_empty() {
        out.push_str("<details class=\"doc-more\"><summary>More</summary>");
        for paragraph in rest {
            out.push_str(&render_doc_paragraph(css_class, paragraph));
        }
        out.push_str("</details>");
    }
    out.push_str("</div>");
    out
}

#[cfg(test)]
mod tests {
    use super::render_doc_block;

    #[test]
    fn render_doc_block_renders_bullets_and_multiline_sections() {
        let lines = vec![
            "Routes speech recognition by language:".to_string(),
            "- English: built-in model".to_string(),
            "  with lower error rate".to_string(),
            "- Other languages: system recognizer".to_string(),
            "".to_string(),
            "# Behavior".to_string(),
            "".to_string(),
            "1. Step one".to_string(),
            "2. Step two".to_string(),
        ];
        let html = render_doc_block("fn", &lines);
        assert!(html.contains("<p class=\"fn doc\">Routes speech recognition by language:</p>"));
        assert!(html.contains("<ul class=\"fn doc-list\"><li>English: built-in model with lower error rate</li><li>Other languages: system recognizer</li></ul>"));
        assert!(html.contains("<p class=\"fn doc doc-heading\"><strong>Behavior</strong></p>"));
        assert!(html.contains("<ol class=\"fn doc-list\"><li>Step one</li><li>Step two</li></ol>"));
        assert!(!html.contains("<table"));
    }
}
