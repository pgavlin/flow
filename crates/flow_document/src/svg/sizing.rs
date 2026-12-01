use super::SvgError;

/// Resolve the outer containing viewport before handing root attributes to usvg.
/// The source has already passed vocabulary validation.
pub(super) fn resolve_root_defaults(source: &str) -> Result<String, SvgError> {
    let doc = roxmltree::Document::parse(source).map_err(|_| SvgError::Invalid)?;
    let root = doc.root_element();
    let mut edits = Vec::new();
    let mut additions = String::new();
    for (name, basis) in [("width", 300.0), ("height", 150.0)] {
        if let Some(attr) = root.attribute_node(name) {
            let length = attr
                .value()
                .parse::<svgtypes::Length>()
                .map_err(|_| SvgError::Invalid)?;
            if length.unit == svgtypes::LengthUnit::Percent {
                edits.push((
                    attr.range_value(),
                    (basis * length.number / 100.0).to_string(),
                ));
            }
        } else if root.attribute("viewBox").is_none() {
            additions.push_str(&format!(" {name}=\"{basis}\""));
        }
    }
    for node in doc.descendants().filter(|n| n.is_element()) {
        for attr in node.attributes() {
            if matches!(
                attr.name(),
                "fill" | "stroke" | "clip-path" | "marker-start" | "marker-mid" | "marker-end"
            ) && let Ok(svgtypes::Paint::FuncIRI(id, None)) =
                svgtypes::Paint::from_str(attr.value())
            {
                let id = super::validation::fragment(id)?;
                let mut quoted = String::new();
                cssparser::serialize_string(&format!("#{id}"), &mut quoted)
                    .map_err(|_| SvgError::Invalid)?;
                edits.push((
                    attr.range_value(),
                    quick_xml::escape::escape(format!("url({quoted})")).into_owned(),
                ));
            }
        }
    }
    let start = root.range().start + 1;
    let name_end = source[start..]
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .ok_or(SvgError::Invalid)?
        + start;
    edits.push((name_end..name_end, additions));
    edits.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
    let mut output = source.to_owned();
    for (range, replacement) in edits {
        output.replace_range(range, &replacement);
    }
    Ok(output)
}
