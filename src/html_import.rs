use htmd::{element_handler::Handlers, Element, HtmlToMarkdown};

pub fn to_markdown(source: &str, filename: &str) -> Result<String, String> {
    let converter = HtmlToMarkdown::builder()
        .skip_tags(vec![
            "head", "title", "script", "style", "template", "iframe", "object", "embed",
            "img", "picture", "svg", "audio", "video",
        ])
        .add_handler(vec!["a"], |handlers: &dyn Handlers, element: Element| {
            let web_link = element.attrs.iter().any(|attr| {
                attr.name.local.as_ref() == "href"
                    && url::Url::parse(&attr.value).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
            });
            if web_link {
                handlers.fallback(element)
            } else {
                Some(handlers.walk_children(element.node))
            }
        })
        .build();
    let body = converter.convert(source).map_err(|error| error.to_string())?;
    let body = body.trim();
    if body.is_empty() {
        return Err("The HTML file has no readable text.".into());
    }
    if body.starts_with("# ") {
        Ok(body.to_owned())
    } else {
        Ok(format!("# {}\n\n{body}", filename.replace(['\n', '\r'], " ")))
    }
}
