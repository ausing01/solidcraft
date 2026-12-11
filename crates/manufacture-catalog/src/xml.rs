//! A minimal XML scanner: elements, attributes and text into a tree, nesting depth and node count
//! bounded. Comments, processing instructions and declarations are skipped; CDATA is text.

/// How deep elements may nest.
pub const MAX_DEPTH: usize = 64;
/// The most nodes (elements and texts) one document may hold.
pub const MAX_NODES: usize = 20_000_000;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    /// Its text children joined, already unescaped.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for n in &self.children {
            if let Node::Text(t) = n {
                out.push_str(t);
            }
        }
        out
    }

    /// The first element named `name` at or below this one, in document order.
    pub fn find(&self, name: &str) -> Option<&Element> {
        if self.name == name {
            return Some(self);
        }
        self.elements().find_map(|e| e.find(name))
    }
}

/// Parses a document into a nameless root element holding its top-level nodes. Elements left open
/// at the end of the text are closed there.
pub fn parse(text: &str) -> Result<Element, String> {
    let mut stack: Vec<Element> = vec![Element::default()];
    let mut nodes = 0usize;
    let mut pos = 0usize;
    let push = |stack: &mut Vec<Element>, node: Node, nodes: &mut usize| -> Result<(), String> {
        *nodes += 1;
        if *nodes > MAX_NODES {
            return Err(format!("more than {MAX_NODES} XML nodes"));
        }
        match stack.last_mut() {
            Some(top) => top.children.push(node),
            None => return Err("an XML element with no parent".into()),
        }
        Ok(())
    };
    while pos < text.len() {
        let rest = text.get(pos..).unwrap_or("");
        let Some(lt) = rest.find('<') else {
            text_node(&mut stack, rest, &mut nodes, &push)?;
            break;
        };
        text_node(&mut stack, rest.get(..lt).unwrap_or(""), &mut nodes, &push)?;
        pos += lt;
        let tag = text.get(pos..).unwrap_or("");
        if tag.starts_with("<!--") {
            pos += skip_to(tag, "-->")?;
        } else if let Some(body) = tag.strip_prefix("<![CDATA[") {
            let end = body.find("]]>").ok_or("a CDATA section with no end")?;
            push(&mut stack, Node::Text(body.get(..end).unwrap_or("").to_string()), &mut nodes)?;
            pos += "<![CDATA[".len() + end + "]]>".len();
        } else if tag.starts_with("<?") {
            pos += skip_to(tag, "?>")?;
        } else if tag.starts_with("<!") {
            pos += skip_to(tag, ">")?;
        } else if let Some(body) = tag.strip_prefix("</") {
            let end = body.find('>').ok_or("a closing tag with no >")?;
            let name = body.get(..end).unwrap_or("").trim();
            close(&mut stack, name)?;
            pos += 2 + end + 1;
        } else {
            let end = tag_end(tag).ok_or("a tag with no >")?;
            let inner = tag.get(1..end).unwrap_or("");
            let (inner, empty) = match inner.strip_suffix('/') {
                Some(i) => (i, true),
                None => (inner, false),
            };
            let element = start_tag(inner)?;
            pos += end + 1;
            if empty {
                push(&mut stack, Node::Element(element), &mut nodes)?;
            } else {
                if stack.len() > MAX_DEPTH {
                    return Err(format!("XML nested deeper than {MAX_DEPTH} levels"));
                }
                nodes += 1;
                if nodes > MAX_NODES {
                    return Err(format!("more than {MAX_NODES} XML nodes"));
                }
                stack.push(element);
            }
        }
    }
    while stack.len() > 1 {
        if let Some(open) = stack.pop()
            && let Some(parent) = stack.last_mut()
        {
            parent.children.push(Node::Element(open));
        }
    }
    stack.pop().ok_or_else(|| "an empty XML document".to_string())
}

type Push = dyn Fn(&mut Vec<Element>, Node, &mut usize) -> Result<(), String>;

fn text_node(stack: &mut Vec<Element>, raw: &str, nodes: &mut usize, push: &Push) -> Result<(), String> {
    if raw.trim().is_empty() {
        return Ok(());
    }
    push(stack, Node::Text(unescape(raw)), nodes)
}

/// The length of `tag` through the end of `end`.
fn skip_to(tag: &str, end: &str) -> Result<usize, String> {
    tag.find(end).map(|i| i + end.len()).ok_or_else(|| format!("no {end} to end a markup section"))
}

/// The index of the `>` that ends a start tag, skipping quoted attribute values.
fn tag_end(tag: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (i, c) in tag.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '>' => return Some(i),
            None => {}
        }
    }
    None
}

fn close(stack: &mut Vec<Element>, name: &str) -> Result<(), String> {
    if stack.len() <= 1 {
        return Err(format!("a closing tag </{name}> with nothing open"));
    }
    match stack.last() {
        Some(top) if top.name == name => {}
        Some(top) => return Err(format!("</{name}> closes <{}>", top.name)),
        None => return Err("nothing open".into()),
    }
    if let Some(done) = stack.pop()
        && let Some(parent) = stack.last_mut()
    {
        parent.children.push(Node::Element(done));
    }
    Ok(())
}

/// A start tag's inside (`name a="1" b='2'`).
fn start_tag(inner: &str) -> Result<Element, String> {
    let inner = inner.trim();
    let name_end = inner.find(char::is_whitespace).unwrap_or(inner.len());
    let name = inner.get(..name_end).unwrap_or("");
    if name.is_empty() {
        return Err("a tag with no name".into());
    }
    let mut attrs = Vec::new();
    let mut rest = inner.get(name_end..).unwrap_or("").trim_start();
    while !rest.is_empty() {
        let eq = rest.find('=').ok_or_else(|| format!("an attribute with no value in <{name}>"))?;
        let key = rest.get(..eq).unwrap_or("").trim();
        let after = rest.get(eq + 1..).unwrap_or("").trim_start();
        let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'');
        let Some(q) = quote else {
            return Err(format!("an attribute value without quotes in <{name}>"));
        };
        let body = after.get(1..).unwrap_or("");
        let close = body.find(q).ok_or_else(|| format!("an attribute value with no closing quote in <{name}>"))?;
        attrs.push((key.to_string(), unescape(body.get(..close).unwrap_or(""))));
        rest = body.get(close + 1..).unwrap_or("").trim_start();
    }
    Ok(Element { name: name.to_string(), attrs, children: Vec::new() })
}

/// Unescapes `&lt; &gt; &amp; &quot; &apos;` and numeric references; a broken reference is kept
/// as written.
pub fn unescape(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(rest.get(..amp).unwrap_or(""));
        let tail = rest.get(amp..).unwrap_or("");
        // A reference is short: look for its `;` in the next few characters only.
        let semi = tail.char_indices().take(12).find(|(_, c)| *c == ';').map(|(i, _)| i);
        let decoded = semi.and_then(|s| tail.get(1..s)).and_then(reference);
        match (decoded, semi) {
            (Some(c), Some(s)) => {
                out.push(c);
                rest = tail.get(s + 1..).unwrap_or("");
            }
            _ => {
                out.push('&');
                rest = tail.get(1..).unwrap_or("");
            }
        }
    }
    out.push_str(rest);
    out
}

fn reference(name: &str) -> Option<char> {
    match name {
        "lt" => Some('<'),
        "gt" => Some('>'),
        "amp" => Some('&'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let num = name.strip_prefix('#')?;
            let code = match num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => num.parse::<u32>().ok()?,
            };
            char::from_u32(code)
        }
    }
}
