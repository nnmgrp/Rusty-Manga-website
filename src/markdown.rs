fn html_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn is_safe_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || trimmed.contains(' ')
        || trimmed.contains('"')
        || trimmed.contains('\'')
        || trimmed.contains('&') && (trimmed.contains("&quot;") || trimmed.contains("&#39;"))
        || trimmed.contains('<')
        || trimmed.contains('>')
    {
        return false;
    }
    trimmed.starts_with("https://")
        || trimmed.starts_with("http://")
        || (trimmed.starts_with('/') && !trimmed.starts_with("//"))
}

pub fn is_safe_local_forum_image(url: &str) -> bool {
    let trimmed = url.trim();
    if !trimmed.starts_with("/media/forum/") {
        return false;
    }
    if trimmed.contains("..")
        || trimmed.contains('\\')
        || trimmed.contains('"')
        || trimmed.contains('\'')
        || trimmed.contains('<')
        || trimmed.contains('>')
        || trimmed.contains(' ')
        || trimmed.contains('?')
        || trimmed.contains('#')
    {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.ends_with(".webp") || lower.ends_with(".gif")
}

/// Извлекает уникальные локальные пути `/media/forum/...` из Markdown-изображений `![alt](/media/forum/...)`.
pub fn extract_forum_image_urls(raw: &str) -> Vec<String> {
    let mut urls: Vec<String> = Vec::new();
    let mut rest = raw;
    while let Some(idx) = rest.find("![") {
        let after = &rest[idx + 2..];
        let Some(rb) = after.find("](") else {
            break;
        };
        let after_lp = &after[rb + 2..];
        let Some(rp) = after_lp.find(')') else {
            break;
        };
        let url = after_lp[..rp].trim();
        if is_safe_local_forum_image(url) && !urls.iter().any(|u| u == url) {
            urls.push(url.to_string());
        }
        rest = &after_lp[rp + 1..];
    }
    urls
}

fn render_inline_md(escaped: &str) -> String {
    // 1. Inline code segments first so markers inside `...` stay literal.
    let mut code_parts: Vec<String> = Vec::new();
    let mut s = String::with_capacity(escaped.len());
    let mut rest = escaped;
    while let Some(start) = rest.find('`') {
        s.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('`') {
            let idx = code_parts.len();
            code_parts.push(format!("<code>{}</code>", &after[..end]));
            s.push_str(&format!("\u{0000}C{idx}\u{0000}"));
            rest = &after[end + 1..];
        } else {
            s.push('`');
            rest = after;
        }
    }
    s.push_str(rest);

    // 2. Safe local Markdown images ![alt](/media/forum/...) before links
    let mut img_parts: Vec<String> = Vec::new();
    let mut with_imgs = String::with_capacity(s.len());
    let mut ir = s.as_str();
    while let Some(pos) = ir.find("![") {
        with_imgs.push_str(&ir[..pos]);
        let after_bang = &ir[pos + 2..];
        if let Some(rb) = after_bang.find("](") {
            let alt = &after_bang[..rb];
            let after_lp = &after_bang[rb + 2..];
            if let Some(rp) = after_lp.find(')') {
                let raw_url = after_lp[..rp].trim();
                if is_safe_local_forum_image(raw_url) {
                    let idx = img_parts.len();
                    img_parts.push(format!(
                        "<a href=\"{raw_url}\" target=\"_blank\" rel=\"noopener\" class=\"forum-image-link forum-md-img-link\"><img src=\"{raw_url}\" alt=\"{alt}\" class=\"forum-attached-img forum-md-img\" loading=\"lazy\"></a>"
                    ));
                    with_imgs.push_str(&format!("\u{0000}I{idx}\u{0000}"));
                    ir = &after_lp[rp + 1..];
                    continue;
                }
            }
        }
        with_imgs.push_str("![");
        ir = after_bang;
    }
    with_imgs.push_str(ir);

    // 3. Safe Markdown links [text](url)
    let mut linked = String::with_capacity(with_imgs.len());
    let mut r = with_imgs.as_str();
    while let Some(lb) = r.find('[') {
        linked.push_str(&r[..lb]);
        let after_lb = &r[lb + 1..];
        if let Some(rb) = after_lb.find("](") {
            let label = &after_lb[..rb];
            let after_lp = &after_lb[rb + 2..];
            if let Some(rp) = after_lp.find(')') {
                let raw_url = &after_lp[..rp];
                let unescaped_check = raw_url.replace("&amp;", "&");
                if is_safe_url(&unescaped_check) && !raw_url.contains('"') {
                    linked.push_str(&format!(
                        "<a href=\"{raw_url}\" target=\"_blank\" rel=\"noopener noreferrer\" class=\"forum-md-link\">{label}</a>"
                    ));
                    r = &after_lp[rp + 1..];
                    continue;
                }
            }
        }
        linked.push('[');
        r = after_lb;
    }
    linked.push_str(r);

    // 3. Bold, strikethrough, italic (non-greedy paired markers)
    let mut formatted = replace_paired(&linked, "**", "<strong>", "</strong>");
    formatted = replace_paired(&formatted, "~~", "<del>", "</del>");
    formatted = replace_paired(&formatted, "*", "<em>", "</em>");

    // 4. Restore inline images and code blocks
    for (idx, img_html) in img_parts.iter().enumerate() {
        formatted = formatted.replace(&format!("\u{0000}I{idx}\u{0000}"), img_html);
    }
    for (idx, code_html) in code_parts.iter().enumerate() {
        formatted = formatted.replace(&format!("\u{0000}C{idx}\u{0000}"), code_html);
    }
    formatted
}

fn replace_paired(input: &str, delim: &str, open: &str, close: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find(delim) {
        out.push_str(&rest[..start]);
        let after = &rest[start + delim.len()..];
        if let Some(end) = after.find(delim) {
            if end > 0 {
                out.push_str(open);
                out.push_str(&after[..end]);
                out.push_str(close);
                rest = &after[end + delim.len()..];
                continue;
            }
        }
        out.push_str(delim);
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Безопасный рендер простого Markdown в HTML: исходный текст экранируется ДО разметки.
pub fn render_markdown(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut html = String::with_capacity(normalized.len() + 32);
    let mut in_list = false;
    let mut in_para = false;

    for raw_line in normalized.split('\n') {
        let trimmed = raw_line.trim_end();
        if trimmed.trim().is_empty() {
            if in_list {
                html.push_str("</ul>");
                in_list = false;
            }
            if in_para {
                html.push_str("</p>");
                in_para = false;
            }
            continue;
        }

        if let Some(h) = trimmed
            .strip_prefix("### ")
            .or_else(|| trimmed.strip_prefix("## "))
            .or_else(|| trimmed.strip_prefix("# "))
        {
            if in_list {
                html.push_str("</ul>");
                in_list = false;
            }
            if in_para {
                html.push_str("</p>");
                in_para = false;
            }
            html.push_str("<h4>");
            html.push_str(&render_inline_md(&html_escape(h.trim())));
            html.push_str("</h4>");
            continue;
        }

        if let Some(q) = trimmed.strip_prefix("> ") {
            if in_list {
                html.push_str("</ul>");
                in_list = false;
            }
            if in_para {
                html.push_str("</p>");
                in_para = false;
            }
            html.push_str("<blockquote>");
            html.push_str(&render_inline_md(&html_escape(q)));
            html.push_str("</blockquote>");
            continue;
        }

        if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            if in_para {
                html.push_str("</p>");
                in_para = false;
            }
            if !in_list {
                html.push_str("<ul>");
                in_list = true;
            }
            html.push_str("<li>");
            html.push_str(&render_inline_md(&html_escape(item)));
            html.push_str("</li>");
            continue;
        }

        if in_list {
            html.push_str("</ul>");
            in_list = false;
        }
        if !in_para {
            html.push_str("<p>");
            in_para = true;
        } else {
            html.push_str("<br>");
        }
        html.push_str(&render_inline_md(&html_escape(trimmed)));
    }
    if in_list {
        html.push_str("</ul>");
    }
    if in_para {
        html.push_str("</p>");
    }
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_markdown_escapes_html_and_blocks_unsafe_links() {
        let md = "### Заголовок\n**Жирный** *курсив* ~~зачёркнутый~~ `код`\n> цитата\n- пункт\n[ok](https://example.com) [bad](javascript:alert(1))\n<script>alert(1)</script>";
        let html = render_markdown(md);
        assert!(html.contains("<h4>Заголовок</h4>"));
        assert!(html.contains("<strong>Жирный</strong>"));
        assert!(html.contains("<em>курсив</em>"));
        assert!(html.contains("<del>зачёркнутый</del>"));
        assert!(html.contains("<code>код</code>"));
        assert!(html.contains("<blockquote>цитата</blockquote>"));
        assert!(html.contains("<ul><li>пункт</li></ul>"));
        assert!(html.contains("href=\"https://example.com\""));
        assert!(!html.contains("href=\"javascript:"));
        assert!(html.contains("[bad](javascript:alert(1))"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    }

    #[test]
    fn render_markdown_allows_only_safe_local_forum_images() {
        let md = "![ok](/media/forum/u-1-abcd.webp) ![gif](/media/forum/u-1-ef01.gif) ![ext](https://evil.com/a.png) ![trav](/media/forum/../x.webp) ![xss](/media/forum/a.webp\" onerror=\"alert(1))";
        let html = render_markdown(md);
        assert!(html.contains("<img src=\"/media/forum/u-1-abcd.webp\" alt=\"ok\""));
        assert!(html.contains("<img src=\"/media/forum/u-1-ef01.gif\" alt=\"gif\""));
        assert!(!html.contains("src=\"https://evil.com/a.png\""));
        assert!(!html.contains("src=\"/media/forum/../x.webp\""));
        assert!(!html.contains("src=\"/media/forum/a.webp"));
        assert!(html.contains("&quot; onerror=&quot;alert(1)"));
        let extracted = extract_forum_image_urls(md);
        assert_eq!(
            extracted,
            vec!["/media/forum/u-1-abcd.webp", "/media/forum/u-1-ef01.gif"]
        );
    }
}
