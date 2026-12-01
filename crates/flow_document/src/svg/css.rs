//! Strict static CSS parsing and selector matching for the SVG profile.
use super::SvgError;

pub(super) struct WorkBudget {
    remaining: std::cell::Cell<usize>,
    exhausted: std::cell::Cell<bool>,
}
impl WorkBudget {
    pub fn new(limit: usize) -> Self {
        Self {
            remaining: std::cell::Cell::new(limit),
            exhausted: std::cell::Cell::new(false),
        }
    }
    pub fn charge(&self, cost: usize) -> bool {
        if self.exhausted.get() {
            return false;
        }
        match self.remaining.get().checked_sub(cost) {
            Some(n) => {
                self.remaining.set(n);
                true
            }
            None => {
                self.exhausted.set(true);
                false
            }
        }
    }
    pub fn check(&self) -> Result<(), SvgError> {
        if self.exhausted.get() {
            Err(SvgError::Limit)
        } else {
            Ok(())
        }
    }
}
use cssparser::{Delimiter, Parser, ToCss, Token};
use roxmltree::Node;

#[derive(Clone, Debug)]
pub(super) struct Declaration {
    pub name: String,
    pub value: String,
    pub important: bool,
}
#[derive(Clone, Debug)]
enum Test {
    Type(String),
    Id(String),
    Class(String),
    Universal,
}
#[derive(Clone, Debug)]
pub(super) struct Selector {
    parts: Vec<(Vec<Test>, bool)>,
}
impl Selector {
    pub fn specificity(&self) -> [usize; 3] {
        let mut s = [0; 3];
        for (tests, _) in &self.parts {
            for t in tests {
                match t {
                    Test::Id(_) => s[0] += 1,
                    Test::Class(_) => s[1] += 1,
                    Test::Type(_) => s[2] += 1,
                    _ => {}
                }
            }
        }
        s
    }
    pub fn matches(&self, node: Node<'_, '_>, work: &WorkBudget) -> bool {
        self.at(self.parts.len() - 1, node, work)
    }
    fn at(&self, i: usize, node: Node<'_, '_>, work: &WorkBudget) -> bool {
        if !work.charge(1) {
            return false;
        }
        if !self.parts[i].0.iter().all(|t| {
            let cost = match t {
                Test::Class(c) => node
                    .attribute("class")
                    .map_or(0, str::len)
                    .saturating_add(c.len()),
                Test::Id(id) => node
                    .attribute("id")
                    .map_or(0, str::len)
                    .saturating_add(id.len()),
                _ => 1,
            };
            if !work.charge(cost) {
                return false;
            }
            match t {
                Test::Type(t) => node.tag_name().name() == t,
                Test::Id(id) => node.attribute("id") == Some(id.as_str()),
                Test::Class(c) => node
                    .attribute("class")
                    .is_some_and(|v| v.split_ascii_whitespace().any(|v| v == c)),
                Test::Universal => true,
            }
        }) {
            return false;
        }
        if i == 0 {
            return true;
        }
        if self.parts[i].1 {
            node.parent_element()
                .is_some_and(|p| self.at(i - 1, p, work))
        } else {
            node.ancestors()
                .skip(1)
                .filter(Node::is_element)
                .any(|p| self.at(i - 1, p, work))
        }
    }
}
pub(super) struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
}
fn invalid<T>() -> Result<T, SvgError> {
    Err(SvgError::Invalid)
}

fn selectors(source: &str) -> Result<Vec<Selector>, SvgError> {
    let mut p = Parser::new(source);
    let mut result = Vec::new();
    let mut parts = Vec::new();
    let mut tests = Vec::new();
    let mut space = false;
    let mut child = false;
    while !p.is_exhausted() {
        let token = p
            .next_including_whitespace()
            .map_err(|_| SvgError::Invalid)?
            .clone();
        if matches!(token, Token::WhiteSpace(_)) {
            space = !tests.is_empty();
            continue;
        }
        if matches!(token, Token::Delim('>')) {
            if tests.is_empty() {
                return invalid();
            }
            parts.push((std::mem::take(&mut tests), child));
            child = true;
            space = false;
            continue;
        }
        if matches!(token, Token::Comma) {
            if tests.is_empty() {
                return invalid();
            }
            parts.push((std::mem::take(&mut tests), child));
            result.push(Selector {
                parts: std::mem::take(&mut parts),
            });
            child = false;
            space = false;
            if p.is_exhausted() {
                return invalid();
            }
            continue;
        }
        if space {
            parts.push((std::mem::take(&mut tests), child));
            child = false;
            space = false;
        }
        let t = match token {
            Token::Ident(s) if tests.is_empty() => Test::Type(s.to_string()),
            Token::Delim('*') if tests.is_empty() => Test::Universal,
            Token::IDHash(s) => Test::Id(s.to_string()),
            Token::Delim('.') => {
                Test::Class(p.expect_ident().map_err(|_| SvgError::Invalid)?.to_string())
            }
            _ => return Err(SvgError::Unsupported("CSS selector".into())),
        };
        tests.push(t);
    }
    if tests.is_empty() {
        return invalid();
    }
    parts.push((tests, child));
    result.push(Selector { parts });
    Ok(result)
}

pub(super) fn declarations(source: &str) -> Result<Vec<Declaration>, SvgError> {
    declarations_parser(&mut Parser::new(source))
}
fn declarations_parser(p: &mut Parser<'_>) -> Result<Vec<Declaration>, SvgError> {
    let mut declarations = Vec::new();
    while !p.is_exhausted() {
        if p.try_parse(|p| p.expect_semicolon()).is_ok() {
            continue;
        }
        let name = p
            .expect_ident()
            .map_err(|_| SvgError::Invalid)?
            .to_ascii_lowercase();
        p.expect_colon().map_err(|_| SvgError::Invalid)?;
        let (mut value, important) = p
            .parse_until_before(Delimiter::Semicolon, |p| {
                let mut value = String::new();
                let mut important = false;
                while !p.is_exhausted() {
                    let token = p.next()?.clone();
                    if token == Token::Delim('!') {
                        p.expect_ident_matching("important")?;
                        p.expect_exhausted()?;
                        important = true;
                        break;
                    }
                    value.push_str(&canonical(token, p, name == "font-family")?);
                    value.push(' ');
                }
                Ok::<_, cssparser::ParseError<()>>((value.trim().to_owned(), important))
            })
            .map_err(|_| SvgError::Invalid)?;
        if value.is_empty() {
            return invalid();
        }
        if matches!(
            value.to_ascii_lowercase().as_str(),
            "initial" | "inherit" | "unset"
        ) {
            value.make_ascii_lowercase();
        }
        declarations.push(Declaration {
            name,
            value,
            important,
        });
        if !p.is_exhausted() {
            p.expect_semicolon().map_err(|_| SvgError::Invalid)?;
        }
    }
    Ok(declarations)
}
fn quoted_url(url: &str) -> String {
    let mut quoted = String::new();
    cssparser::serialize_string(url, &mut quoted).expect("writing to String cannot fail");
    format!("url({quoted})")
}

fn canonical(
    token: Token<'_>,
    p: &mut Parser<'_>,
    family: bool,
) -> Result<String, cssparser::ParseError<()>> {
    Ok(match token {
        Token::Ident(s) => {
            if s.eq_ignore_ascii_case("currentcolor") {
                "currentColor".into()
            } else if family {
                s.to_string()
            } else {
                s.to_ascii_lowercase()
            }
        }
        Token::UnquotedUrl(url) => quoted_url(&url),
        Token::Function(name) if name.eq_ignore_ascii_case("url") => {
            let url = p.parse_nested_block(|p| {
                let s = p.expect_string()?.to_string();
                p.expect_exhausted()?;
                Ok::<_, cssparser::ParseError<()>>(s)
            })?;
            quoted_url(&url)
        }
        Token::Function(name)
            if matches!(
                name.to_ascii_lowercase().as_str(),
                "rgb" | "rgba" | "hsl" | "hsla"
            ) =>
        {
            let contents = p.parse_nested_block(|p| {
                let mut s = String::new();
                while !p.is_exhausted() {
                    let t = p.next()?.clone();
                    if !matches!(
                        t,
                        Token::Number { .. } | Token::Percentage { .. } | Token::Comma
                    ) {
                        return Err(cssparser::ParseError::custom(()));
                    }
                    s.push_str(&t.to_css_string());
                    s.push(' ');
                }
                Ok::<_, cssparser::ParseError<()>>(s)
            })?;
            format!("{}({contents})", name.to_ascii_lowercase())
        }
        Token::Function(_)
        | Token::AtKeyword(_)
        | Token::BadUrl(_)
        | Token::BadString(_)
        | Token::CurlyBracketBlock
        | Token::SquareBracketBlock
        | Token::ParenthesisBlock => return Err(cssparser::ParseError::custom(())),
        t => t.to_css_string(),
    })
}

pub(super) fn stylesheet(source: &str) -> Result<Vec<Rule>, SvgError> {
    let mut p = Parser::new(source);
    let mut rules = Vec::new();
    while !p.is_exhausted() {
        let prelude = p
            .parse_until_before(Delimiter::CurlyBracketBlock, |p| {
                let start = p.position();
                while !p.is_exhausted() {
                    p.next()?;
                }
                Ok::<_, cssparser::ParseError<()>>(p.slice_from(start).to_owned())
            })
            .map_err(|_| SvgError::Invalid)?;
        let selectors = selectors(&prelude)?;
        p.expect_curly_bracket_block()
            .map_err(|_| SvgError::Invalid)?;
        let declarations = p
            .parse_nested_block(|p| {
                declarations_parser(p).map_err(|_| cssparser::ParseError::<()>::custom(()))
            })
            .map_err(|_| SvgError::Invalid)?;
        rules.push(Rule {
            selectors,
            declarations,
        });
    }
    Ok(rules)
}
