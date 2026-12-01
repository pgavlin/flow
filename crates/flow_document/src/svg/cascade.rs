//! Resolve the author cascade into presentation attributes before usvg parsing.
use super::{SvgError, SvgLimits, css, validation};
use std::collections::BTreeMap;

pub(super) fn property(name: &str) -> bool {
    matches!(
        name,
        "color"
            | "fill"
            | "fill-rule"
            | "fill-opacity"
            | "stroke"
            | "stroke-width"
            | "stroke-opacity"
            | "stroke-linecap"
            | "stroke-linejoin"
            | "stroke-miterlimit"
            | "stroke-dasharray"
            | "stroke-dashoffset"
            | "paint-order"
            | "opacity"
            | "display"
            | "visibility"
            | "font-family"
            | "font-size"
            | "font-weight"
            | "font-style"
            | "text-anchor"
            | "letter-spacing"
            | "word-spacing"
            | "dominant-baseline"
            | "alignment-baseline"
            | "direction"
            | "unicode-bidi"
            | "marker-start"
            | "marker-mid"
            | "marker-end"
            | "clip-path"
            | "clip-rule"
            | "stop-color"
            | "stop-opacity"
    )
}
fn initial(name: &str) -> &'static str {
    match name {
        "color" | "fill" | "stop-color" => "black",
        "stroke" | "stroke-dasharray" | "marker-start" | "marker-mid" | "marker-end"
        | "clip-path" => "none",
        "opacity" | "fill-opacity" | "stroke-opacity" | "stop-opacity" => "1",
        "stroke-width" => "1",
        "stroke-miterlimit" => "4",
        "stroke-dashoffset" => "0",
        "fill-rule" | "clip-rule" => "nonzero",
        "stroke-linecap" => "butt",
        "stroke-linejoin" => "miter",
        "display" => "inline",
        "visibility" => "visible",
        "text-anchor" => "start",
        "font-size" => "12",
        "font-family" => "serif",
        "direction" => "ltr",
        "dominant-baseline" => "auto",
        "alignment-baseline" => "baseline",
        _ => "normal",
    }
}
fn inherited(name: &str) -> bool {
    !matches!(
        name,
        "opacity"
            | "display"
            | "clip-path"
            | "unicode-bidi"
            | "alignment-baseline"
            | "stop-color"
            | "stop-opacity"
    )
}
fn check(
    d: &css::Declaration,
    tag: &str,
    limits: &SvgLimits,
    refs: &mut Vec<(String, String)>,
    work: &css::WorkBudget,
) -> Result<(), SvgError> {
    if d.value.len() > limits.max_css_value_bytes
        || !work.charge(d.name.len().saturating_add(d.value.len()))
    {
        return Err(SvgError::Limit);
    }
    if !property(&d.name) || !validation::attribute(tag, &d.name) {
        return Err(SvgError::Unsupported(d.name.clone()));
    }
    if !matches!(d.value.as_str(), "inherit" | "initial" | "unset") {
        validation::value(tag, &d.name, &d.value, &mut 0, limits, refs)?;
    }
    if refs.len() > limits.max_references {
        return Err(SvgError::Limit);
    }
    Ok(())
}

pub(super) fn normalize(source: &str, limits: &SvgLimits) -> Result<String, SvgError> {
    let doc = roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            nodes_limit: limits.max_nodes,
            ..Default::default()
        },
    )
    .map_err(|_| SvgError::Invalid)?;
    let nodes: Vec<_> = doc.descendants().filter(|n| n.is_element()).collect();
    let work = css::WorkBudget::new(limits.max_css_work);
    let mut rules = Vec::new();
    let mut bytes = 0usize;
    let mut edits = Vec::new();
    let mut decl_count = 0usize;
    let mut selector_count = 0usize;
    for node in &nodes {
        if node.tag_name().name() == "style" {
            if node.tag_name().namespace() != Some("http://www.w3.org/2000/svg")
                || node.parent_element() != Some(doc.root_element())
                || node.children().any(|n| n.is_element())
                || node.attributes().any(|a| {
                    a.namespace().is_some() || !matches!(a.name(), "id" | "class" | "type")
                })
                || node.attribute("type").is_some_and(|v| v != "text/css")
            {
                return Err(SvgError::Invalid);
            }
            let text: String = node
                .children()
                .filter(|n| n.is_text())
                .filter_map(|n| n.text())
                .collect();
            bytes = bytes.checked_add(text.len()).ok_or(SvgError::Limit)?;
            if bytes > limits.max_css_bytes {
                return Err(SvgError::Limit);
            }
            for rule in css::stylesheet(&text)? {
                selector_count += rule.selectors.len();
                decl_count += rule.declarations.len();
                rules.push(rule);
                if rules.len() > limits.max_css_rules
                    || selector_count > limits.max_css_selectors
                    || decl_count > limits.max_css_declarations
                {
                    return Err(SvgError::Limit);
                }
            }
            edits.push((node.range(), String::new()));
        }
    }
    let mut refs = Vec::new();
    // Validate declarations even when selectors match nothing or lose the cascade.
    for rule in &rules {
        for d in &rule.declarations {
            let mut matched = false;
            for node in &nodes {
                let matches = rule.selectors.iter().any(|s| s.matches(*node, &work));
                work.check()?;
                if matches {
                    matched = true;
                    check(d, node.tag_name().name(), limits, &mut refs, &work)?;
                    validation::context(*node, &d.name)?;
                }
            }
            if !matched {
                if !property(&d.name) {
                    return Err(SvgError::Unsupported(d.name.clone()));
                }
                let tag = if d.name.starts_with("stop-") {
                    "stop"
                } else if d.name == "clip-rule" {
                    "clipPath"
                } else {
                    "svg"
                };
                check(d, tag, limits, &mut refs, &work)?;
            }
        }
    }
    type Key = (bool, [usize; 4], usize);
    let mut computed: std::collections::HashMap<roxmltree::NodeId, BTreeMap<String, String>> =
        std::collections::HashMap::new();
    for node in &nodes {
        if node.tag_name().name() == "style" {
            continue;
        }
        let tag = node.tag_name().name();
        let parent = node.parent_element().and_then(|p| computed.get(&p.id()));
        let mut winners: BTreeMap<String, (Key, String)> = BTreeMap::new();
        let mut effective = BTreeMap::new();
        if let Some(parent) = parent {
            for (name, value) in parent {
                if inherited(name) {
                    if !work.charge(name.len().saturating_add(value.len())) {
                        return Err(SvgError::Limit);
                    }
                    effective.insert(name.clone(), value.clone());
                }
            }
        }
        for a in node.attributes() {
            if a.namespace().is_none() && property(a.name()) {
                if !work.charge(a.name().len().saturating_add(a.value().len())) {
                    return Err(SvgError::Limit);
                }
                effective.insert(a.name().into(), a.value().into());
            }
        }
        let mut order = 0;
        for rule in &rules {
            if let Some(s) = rule
                .selectors
                .iter()
                .filter(|s| s.matches(*node, &work))
                .map(|s| s.specificity())
                .max()
            {
                for d in &rule.declarations {
                    order += 1;
                    let key = (d.important, [0, s[0], s[1], s[2]], order);
                    if winners.get(&d.name).is_none_or(|(old, _)| key >= *old) {
                        if !work.charge(d.name.len().saturating_add(d.value.len())) {
                            return Err(SvgError::Limit);
                        }
                        winners.insert(d.name.clone(), (key, d.value.clone()));
                    }
                }
            }
        }
        if let Some(a) = node.attribute_node("style") {
            bytes = bytes.checked_add(a.value().len()).ok_or(SvgError::Limit)?;
            if bytes > limits.max_css_bytes {
                return Err(SvgError::Limit);
            }
            for d in css::declarations(a.value())? {
                decl_count += 1;
                if decl_count > limits.max_css_declarations {
                    return Err(SvgError::Limit);
                }
                check(&d, tag, limits, &mut refs, &work)?;
                validation::context(*node, &d.name)?;
                order += 1;
                let key = (d.important, [1, 0, 0, 0], order);
                if winners.get(&d.name).is_none_or(|(old, _)| key >= *old) {
                    winners.insert(d.name, (key, d.value));
                }
            }
            edits.push((a.range(), String::new()));
        }
        let mut additions = String::new();
        for (name, (_, value)) in winners {
            let value = match value.as_str() {
                "initial" => initial(&name).into(),
                "inherit" => parent
                    .and_then(|p| p.get(&name))
                    .cloned()
                    .unwrap_or_else(|| initial(&name).into()),
                "unset" if inherited(&name) => parent
                    .and_then(|p| p.get(&name))
                    .cloned()
                    .unwrap_or_else(|| initial(&name).into()),
                "unset" => initial(&name).into(),
                _ => value,
            };
            if let Some(a) = node.attribute_node(name.as_str()) {
                edits.push((a.range(), String::new()));
            }
            let addition = format!(" {name}=\"{}\"", quick_xml::escape::escape(&value));
            if !work.charge(addition.len()) {
                return Err(SvgError::Limit);
            }
            additions.push_str(&addition);
            effective.insert(name, value);
        }
        work.check()?;
        computed.insert(node.id(), effective);
        if !additions.is_empty() {
            let start = node.range().start + 1;
            let end = source[start..]
                .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
                .ok_or(SvgError::Invalid)?
                + start;
            edits.push((end..end, additions));
        }
    }
    if refs.len() > limits.max_references {
        return Err(SvgError::Limit);
    }
    for (id, property) in refs {
        let target = nodes
            .iter()
            .find(|n| n.attribute("id") == Some(id.as_str()))
            .map(|n| n.tag_name().name());
        let valid = match property.as_str() {
            "fill" | "stroke" => matches!(target, Some("linearGradient" | "radialGradient")),
            "clip-path" => target == Some("clipPath"),
            _ => target == Some("marker"),
        };
        if !valid {
            return Err(SvgError::Invalid);
        }
    }
    edits.sort_by_key(|(range, _)| range.start);
    let mut length = source.len();
    for (range, value) in &edits {
        length = length
            .checked_sub(range.len())
            .and_then(|n| n.checked_add(value.len()))
            .ok_or(SvgError::Limit)?;
    }
    if length > limits.max_expanded_source_bytes {
        return Err(SvgError::Limit);
    }
    let mut result = String::with_capacity(length);
    let mut cursor = 0;
    for (range, value) in edits {
        if range.start < cursor {
            return Err(SvgError::Invalid);
        }
        result.push_str(&source[cursor..range.start]);
        result.push_str(&value);
        cursor = range.end;
    }
    result.push_str(&source[cursor..]);
    Ok(result)
}
