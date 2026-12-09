use html5ever::tokenizer::{
    states::RawKind, BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer,
};
use regex::Regex;
use reqwest::Url;
use std::{cell::RefCell, sync::LazyLock};

#[derive(Default)]
struct Content {
    title: String,
    text: String,
    skipped: String,
    in_title: bool,
    main: Option<usize>,
    end: Option<usize>,
    anchor: Option<usize>,
}

struct Reader<'a> {
    base: &'a Url,
    anchor: &'a str,
    content: RefCell<Content>,
}

impl TokenSink for Reader<'_> {
    type Handle = ();
    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        let mut c = self.content.borrow_mut();
        if c.text.len() > 8 * 1024 * 1024 {
            return TokenSinkResult::Continue;
        }
        match token {
            Token::CharacterTokens(text) if c.in_title => c.title.push_str(&text),
            Token::CharacterTokens(text) if c.skipped.is_empty() => c.text.push_str(&text),
            Token::TagToken(tag) => {
                let name = tag.name.as_ref();
                let start = tag.kind == TagKind::StartTag;
                let attr = |key| {
                    tag.attrs
                        .iter()
                        .find(|a| a.name.local.as_ref() == key)
                        .map(|a| a.value.as_ref())
                };
                if !c.skipped.is_empty() {
                    if !start && name == c.skipped {
                        c.skipped.clear();
                    }
                } else if start && matches!(name, "style" | "script" | "nav" | "svg" | "noscript") {
                    c.skipped = name.into();
                    if matches!(name, "style" | "script") {
                        return TokenSinkResult::RawData(if name == "script" {
                            RawKind::ScriptData
                        } else {
                            RawKind::Rawtext
                        });
                    }
                } else {
                    if start
                        && !self.anchor.is_empty()
                        && [attr("id"), attr("name")].contains(&Some(self.anchor))
                    {
                        c.anchor = Some(c.text.len());
                    }
                    match name {
                        "main" if start => c.main = Some(c.text.len()),
                        "main" => c.end = Some(c.text.len()),
                        "title" => c.in_title = start,
                        "a" if start => {
                            if let Some(link) = attr("href")
                                .and_then(|s| self.base.join(s).ok())
                                .filter(|u| matches!(u.scheme(), "http" | "https"))
                            {
                                c.text.push_str(&format!(" <{link}> "));
                            }
                        }
                        "p" | "br" | "li" | "tr" | "pre" | "article" | "section" | "h1" | "h2"
                        | "h3" | "h4" | "h5" | "h6" => c.text.push('\n'),
                        "td" | "th" if !start => c.text.push('\t'),
                        _ => {}
                    }
                    if start {
                        if let Some(role) = attr("data-message-author-role") {
                            c.text.push_str(&format!("\n{role}: "));
                        }
                    }
                }
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

pub struct Document {
    pub title: String,
    pub text: String,
    pub offset: usize,
    pub missing_anchor: bool,
}
impl Document {
    pub fn read(bytes: &[u8], media: &str, url: &Url, original: &str) -> Option<Self> {
        let input = std::str::from_utf8(bytes).ok()?;
        let original = Url::parse(original).ok()?;
        let anchor = percent_encoding::percent_decode_str(original.fragment().unwrap_or(""))
            .decode_utf8_lossy();
        let (title, text, position) = if media.starts_with("text/html")
            || media.starts_with("application/xhtml+xml")
        {
            let input_queue = BufferQueue::default();
            input_queue.push_back(input.into());
            let parser = Tokenizer::new(
                Reader {
                    base: url,
                    anchor: &anchor,
                    content: Default::default(),
                },
                Default::default(),
            );
            let _ = parser.feed(&input_queue);
            parser.end();
            let c = parser.sink.content.into_inner();
            if c.text.len() > 8 * 1024 * 1024 {
                return None;
            }
            let start = c.main.unwrap_or(0);
            let text = c.text.get(start..c.end.unwrap_or(c.text.len()))?;
            if text.trim() == format!("<{url}> Check out this chat") {
                return None;
            }
            (
                c.title,
                text.to_owned(),
                c.anchor
                    .and_then(|pos| pos.checked_sub(start))
                    .filter(|&p| p <= text.len()),
            )
        } else {
            static LINKS: LazyLock<Regex> =
                LazyLock::new(|| Regex::new(r"\]\(([^\s()]+)\)").unwrap());
            let text = if url.path().ends_with(".md") {
                let mut out = String::new();
                let mut end = 0;
                for cap in LINKS.captures_iter(input) {
                    let found = cap.get(0)?;
                    out.push_str(&input[end..found.start()]);
                    match url.join(&cap[1]) {
                        Ok(link) => out.push_str(&format!("]({link})")),
                        Err(_) => out.push_str(found.as_str()),
                    }
                    if out.len() > 8 * 1024 * 1024 {
                        return None;
                    }
                    end = found.end();
                }
                out.push_str(&input[end..]);
                out
            } else {
                input.to_owned()
            };
            let pos = (!anchor.is_empty())
                .then(|| {
                    text.find(&format!("name=\"{anchor}\""))
                        .or_else(|| text.find(&format!("id=\"{anchor}\"")))
                })
                .flatten()
                .and_then(|p| {
                    text[p..].find('>').map(|n| {
                        let after = p + n + 1;
                        if text[after..].starts_with("</a>") {
                            after + 4
                        } else {
                            after
                        }
                    })
                })
                .or_else(|| {
                    let mut offset = 0;
                    for line in text.split_inclusive('\n') {
                        if let Some((marks, heading)) = line.trim_end().split_once(' ') {
                            if marks.starts_with('#')
                                && marks.len() <= 6
                                && marks.bytes().all(|b| b == b'#')
                            {
                                let slug: String = heading
                                    .to_lowercase()
                                    .chars()
                                    .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '_' | '-'))
                                    .map(|c| if c == ' ' { '-' } else { c })
                                    .collect();
                                if slug == anchor {
                                    return Some(offset);
                                }
                            }
                        }
                        offset += line.len();
                    }
                    None
                });
            let title = text
                .lines()
                .find_map(|s| s.strip_prefix("# "))
                .unwrap_or("")
                .to_owned();
            (title, text, pos)
        };
        if text.trim().is_empty() {
            return None;
        }
        Some(Self {
            title,
            text,
            offset: position.unwrap_or(0),
            missing_anchor: !anchor.is_empty() && position.is_none(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_main_and_preserves_turns_and_links() {
        let url = Url::parse("https://example.org/shared").unwrap();
        let doc=Document::read(br#"<title>Discussion</title><nav>ignore</nav><main><p data-message-author-role="user">First</p><script>hidden</script><p id="reply" data-message-author-role="assistant">Last <a href="/paper">paper</a></p></main>"#,"text/html",&url,"https://example.org/shared#reply").unwrap();
        assert_eq!(doc.title, "Discussion");
        assert!(doc.text.contains("user: First"));
        assert!(doc.text[doc.offset..].contains("assistant: Last"));
        assert!(doc.text.contains("https://example.org/paper"));
        assert!(!doc.text.contains("hidden"));
        assert!(Document::read(
            br#"<a href="/shared">Check out this chat</a>"#,
            "text/html",
            &url,
            url.as_str()
        )
        .is_none());
    }
    #[test]
    fn focuses_named_markdown_anchor() {
        let url = Url::parse("https://example.org/docs/model.md").unwrap();
        let input =
            b"# Model\nIntro\n<a name=\"2.3\"></a>\n### Model Training\n[config](../config.yml)";
        let doc = Document::read(
            input,
            "text/plain",
            &url,
            "https://example.org/docs/model.md#2.3",
        )
        .unwrap();
        assert!(doc.text[doc.offset..]
            .trim_start()
            .starts_with("### Model Training"));
        assert!(doc.offset > 0 && !doc.missing_anchor);
        assert!(doc.text.contains("https://example.org/config.yml"));
        assert!(
            Document::read(
                input,
                "text/plain",
                &url,
                "https://example.org/docs/model.md#missing"
            )
            .unwrap()
            .missing_anchor
        );
    }
}
