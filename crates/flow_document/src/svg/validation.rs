//! Explicit source validation. Unsupported profile portions fail closed.
use super::{SvgError, SvgLimits};
use roxmltree::Node;
use std::collections::HashMap;

// Conservative pre-normalization bound: marker instances multiply source geometry.
pub(super) fn marker_work(source: &str, limits: &SvgLimits) -> Result<(), SvgError> {
    let doc = roxmltree::Document::parse(source).map_err(|_| SvgError::Invalid)?;
    let mut main = 0usize;
    let mut marker = 0usize;
    let mut enabled = false;
    for n in doc.descendants().filter(Node::is_element) {
        enabled |= n.attributes().any(|a| {
            matches!(a.name(), "marker-start" | "marker-mid" | "marker-end") && a.value() != "none"
        });
        if !shape(n.tag_name().name()) {
            continue;
        }
        let count = match n.tag_name().name() {
            "path" => svgtypes::PathParser::from(n.attribute("d").unwrap_or("")).count(),
            "polyline" | "polygon" => {
                svgtypes::NumberListParser::from(n.attribute("points").unwrap_or("")).count() / 2
            }
            _ => 8,
        };
        if n.ancestors().any(|a| a.has_tag_name((SVG, "marker"))) {
            marker = marker.checked_add(count).ok_or(SvgError::Limit)?;
        } else {
            main = main.checked_add(count).ok_or(SvgError::Limit)?;
        }
    }
    if enabled
        && (main
            .checked_mul(3)
            .is_none_or(|n| n > limits.max_references)
            || main
                .checked_mul(marker)
                .and_then(|n| n.checked_mul(3))
                .is_none_or(|n| n > limits.max_path_segments))
    {
        return Err(SvgError::Limit);
    }
    Ok(())
}

const SVG: &str = "http://www.w3.org/2000/svg";
const XML: &str = "http://www.w3.org/XML/1998/namespace";
pub(super) fn fragment(value: &str) -> Result<String, SvgError> {
    let mut decoded = Vec::new();
    let mut bytes = value.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let a = bytes
                .next()
                .and_then(|b| (b as char).to_digit(16))
                .ok_or(SvgError::Invalid)?;
            let b = bytes
                .next()
                .and_then(|b| (b as char).to_digit(16))
                .ok_or(SvgError::Invalid)?;
            decoded.push((a * 16 + b) as u8);
        } else {
            decoded.push(b);
        }
    }
    let result = String::from_utf8(decoded).map_err(|_| SvgError::Invalid)?;
    if result.is_empty() || result.chars().any(char::is_whitespace) {
        return Err(SvgError::Invalid);
    }
    Ok(result)
}

fn finite_coordinate(value: f64) -> bool {
    value.is_finite() && value.abs() <= f32::MAX as f64
}

fn unsupported(name: &str) -> SvgError {
    SvgError::Unsupported(name.into())
}
fn shape(tag: &str) -> bool {
    matches!(
        tag,
        "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon"
    )
}
fn child(parent: &str, tag: &str) -> bool {
    match parent {
        "svg" => shape(tag) || matches!(tag, "g" | "text" | "defs" | "style" | "title" | "desc"),
        "g" => shape(tag) || matches!(tag, "g" | "text" | "title" | "desc"),
        "defs" => matches!(
            tag,
            "linearGradient" | "radialGradient" | "marker" | "clipPath" | "title" | "desc"
        ),
        "marker" | "clipPath" => shape(tag) || matches!(tag, "g" | "title" | "desc"),
        "linearGradient" | "radialGradient" => matches!(tag, "stop" | "title" | "desc"),
        "text" => matches!(tag, "tspan" | "title" | "desc"),
        "tspan" => tag == "tspan",
        _ => false,
    }
}
pub(super) fn attribute(tag: &str, name: &str) -> bool {
    if name == "style" {
        return matches!(
            tag,
            "svg" | "g" | "text" | "tspan" | "marker" | "clipPath" | "stop"
        ) || shape(tag);
    }
    if matches!(name, "id" | "class") {
        return true;
    }
    let paint = matches!(tag, "svg" | "g" | "text" | "tspan" | "marker") || shape(tag);
    if paint
        && matches!(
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
        )
    {
        return true;
    }
    if matches!(tag, "svg" | "g" | "text" | "tspan")
        && matches!(
            name,
            "font-family"
                | "font-size"
                | "font-weight"
                | "font-style"
                | "text-anchor"
                | "letter-spacing"
                | "word-spacing"
                | "direction"
                | "unicode-bidi"
                | "dominant-baseline"
                | "alignment-baseline"
        )
    {
        return true;
    }
    if (tag == "svg" || tag == "g" || shape(tag))
        && matches!(name, "marker-start" | "marker-mid" | "marker-end")
    {
        return true;
    }
    if (matches!(tag, "svg" | "g" | "text" | "tspan") || shape(tag)) && name == "clip-path" {
        return true;
    }
    if (tag == "clipPath" || tag == "g" || shape(tag)) && name == "clip-rule" {
        return true;
    }
    if (matches!(tag, "g" | "text" | "clipPath") || shape(tag)) && name == "transform" {
        return true;
    }
    match tag {
        "svg" => matches!(
            name,
            "version" | "width" | "height" | "viewBox" | "preserveAspectRatio"
        ),
        "path" => name == "d",
        "rect" => matches!(name, "x" | "y" | "width" | "height" | "rx" | "ry"),
        "circle" => matches!(name, "cx" | "cy" | "r"),
        "ellipse" => matches!(name, "cx" | "cy" | "rx" | "ry"),
        "line" => matches!(name, "x1" | "y1" | "x2" | "y2"),
        "polyline" | "polygon" => name == "points",
        "text" | "tspan" => matches!(name, "x" | "y" | "dx" | "dy" | "rotate"),
        "linearGradient" => matches!(
            name,
            "x1" | "y1" | "x2" | "y2" | "gradientUnits" | "gradientTransform" | "spreadMethod"
        ),
        "radialGradient" => matches!(
            name,
            "cx" | "cy"
                | "r"
                | "fx"
                | "fy"
                | "fr"
                | "gradientUnits"
                | "gradientTransform"
                | "spreadMethod"
        ),
        "style" => name == "type",
        "stop" => matches!(name, "offset" | "stop-color" | "stop-opacity"),
        "marker" => matches!(
            name,
            "refX"
                | "refY"
                | "markerWidth"
                | "markerHeight"
                | "markerUnits"
                | "orient"
                | "viewBox"
                | "preserveAspectRatio"
        ),
        "clipPath" => name == "clipPathUnits",
        _ => false,
    }
}

pub(super) fn context(node: Node<'_, '_>, name: &str) -> Result<(), SvgError> {
    let clip = node.ancestors().any(|n| n.has_tag_name((SVG, "clipPath")));
    let marker = node.ancestors().any(|n| n.has_tag_name((SVG, "marker")));
    if name == "clip-rule" && !clip {
        return Err(unsupported(name));
    }
    if clip && super::cascade::property(name) && name != "clip-rule" {
        return Err(unsupported(name));
    }
    if marker
        && matches!(
            name,
            "clip-path" | "marker-start" | "marker-mid" | "marker-end"
        )
    {
        return Err(unsupported(name));
    }
    Ok(())
}

pub(super) fn validate(source: &str, limits: &SvgLimits) -> Result<bool, SvgError> {
    if source.len() > limits.max_source_bytes {
        return Err(SvgError::Limit);
    }
    let mut reader = quick_xml::Reader::from_str(source);
    loop {
        match reader.read_event().map_err(|_| SvgError::Invalid)? {
            quick_xml::events::Event::DocType(_) => return Err(unsupported("DOCTYPE")),
            quick_xml::events::Event::Decl(decl) => {
                if decl.version().map_err(|_| SvgError::Invalid)?.as_ref() != b"1.0" {
                    return Err(SvgError::Invalid);
                }
                if let Some(encoding) = decl.encoding()
                    && !encoding
                        .map_err(|_| SvgError::Invalid)?
                        .as_ref()
                        .eq_ignore_ascii_case(b"UTF-8")
                {
                    return Err(SvgError::Invalid);
                }
            }
            quick_xml::events::Event::Eof => break,
            _ => {}
        }
    }
    let doc = roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            nodes_limit: limits.max_nodes,
            ..Default::default()
        },
    )
    .map_err(|error| {
        if matches!(error, roxmltree::Error::NodesLimitReached) {
            SvgError::Limit
        } else {
            SvgError::Invalid
        }
    })?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg" || root.tag_name().namespace() != Some(SVG) {
        return Err(SvgError::Invalid);
    }
    let mut ids = HashMap::new();
    let mut references = Vec::new();
    let mut segments = 0usize;
    let mut text = false;
    let mut stops = 0usize;
    let mut text_characters = 0usize;
    for node in doc.descendants() {
        if node.is_pi() {
            return Err(unsupported("processing instruction"));
        }
        if node.is_text() {
            let parent = node
                .parent_element()
                .map(|n| n.tag_name().name())
                .unwrap_or("");
            if matches!(parent, "text" | "tspan") {
                text_characters = text_characters
                    .checked_add(
                        node.text()
                            .unwrap_or("")
                            .chars()
                            .take(limits.max_text_characters.saturating_add(1))
                            .count(),
                    )
                    .ok_or(SvgError::Limit)?;
                if text_characters > limits.max_text_characters {
                    return Err(SvgError::Limit);
                }
            }
            if !matches!(parent, "text" | "tspan" | "title" | "desc" | "style")
                && !node.text().unwrap_or("").trim().is_empty()
            {
                return Err(SvgError::Invalid);
            }
        }
        if !node.is_element() {
            continue;
        }
        let tag = node.tag_name().name();
        if node.tag_name().namespace() != Some(SVG) {
            return Err(unsupported(tag));
        }
        if node.ancestors().filter(Node::is_element).count() > limits.max_depth as usize {
            return Err(SvgError::Limit);
        }
        if node != root && !child(node.parent_element().unwrap().tag_name().name(), tag) {
            return Err(unsupported(tag));
        }
        if node
            .ancestors()
            .skip(1)
            .any(|n| n.has_tag_name((SVG, "clipPath")) || n.has_tag_name((SVG, "marker")))
            && !shape(tag)
            && !matches!(tag, "g" | "title" | "desc")
        {
            return Err(unsupported(tag));
        }
        text |= matches!(tag, "text" | "tspan");
        if tag == "stop" {
            stops += 1;
            if stops > limits.max_total_gradient_stops {
                return Err(SvgError::Limit);
            }
        }
        if matches!(tag, "linearGradient" | "radialGradient")
            && node
                .children()
                .filter(|n| n.has_tag_name((SVG, "stop")))
                .count()
                > limits.max_gradient_stops
        {
            return Err(SvgError::Limit);
        }
        if let Some(id) = node.attribute("id")
            && (id.is_empty()
                || id.chars().any(char::is_whitespace)
                || ids.insert(id, tag).is_some())
        {
            return Err(SvgError::Invalid);
        }
        for attr in node.attributes() {
            let name = attr.name();
            context(node, name)?;
            if attr.namespace() == Some(XML)
                && (name == "lang"
                    || (name == "space"
                        && matches!(tag, "text" | "tspan")
                        && matches!(attr.value(), "default" | "preserve")))
            {
                continue;
            }
            if attr.namespace().is_some() || !attribute(tag, name) {
                return Err(unsupported(name));
            }
            value(
                tag,
                name,
                attr.value(),
                &mut segments,
                limits,
                &mut references,
            )?;
        }
    }
    if references.len() > limits.max_references {
        return Err(SvgError::Limit);
    }
    for (id, property) in references {
        let target = ids.get(id.as_str()).copied();
        let valid = match property.as_str() {
            "fill" | "stroke" => matches!(target, Some("linearGradient" | "radialGradient")),
            "clip-path" => target == Some("clipPath"),
            _ => target == Some("marker"),
        };
        if !valid {
            return Err(SvgError::Invalid);
        }
    }
    Ok(text)
}

pub(super) fn value(
    tag: &str,
    name: &str,
    raw: &str,
    segments: &mut usize,
    limits: &SvgLimits,
    references: &mut Vec<(String, String)>,
) -> Result<(), SvgError> {
    let v = raw.trim();
    let valid = match name {
        "id" | "class" | "style" => true,
        "type" => v == "text/css",
        "version" => matches!(v, "1.1" | "2.0"),
        "fill" | "stroke" => match svgtypes::Paint::from_str(v) {
            Ok(
                svgtypes::Paint::None | svgtypes::Paint::CurrentColor | svgtypes::Paint::Color(_),
            ) => true,
            Ok(svgtypes::Paint::FuncIRI(iri, None)) => {
                if let Ok(id) = fragment(iri) {
                    references.push((id, name.to_owned()));
                    true
                } else {
                    false
                }
            }
            _ => false,
        },
        "color" | "stop-color" => v == "currentColor" || v.parse::<svgtypes::Color>().is_ok(),
        "fill-rule" | "clip-rule" => matches!(v, "nonzero" | "evenodd"),
        "markerUnits" => matches!(v, "strokeWidth" | "userSpaceOnUse"),
        "clipPathUnits" => matches!(v, "userSpaceOnUse" | "objectBoundingBox"),
        "marker-start" | "marker-mid" | "marker-end" | "clip-path" => {
            if v == "none" {
                true
            } else if let Ok(svgtypes::Paint::FuncIRI(id, None)) = svgtypes::Paint::from_str(v) {
                references.push((fragment(id)?, name.into()));
                true
            } else {
                false
            }
        }
        "orient" => {
            matches!(v, "auto" | "auto-start-reverse")
                || v.parse::<svgtypes::Angle>()
                    .is_ok_and(|a| a.number.is_finite())
        }
        "stroke-dasharray" if v == "none" => true,
        "paint-order" => v.parse::<svgtypes::PaintOrder>().is_ok(),
        "dominant-baseline" => matches!(
            v,
            "auto"
                | "use-script"
                | "no-change"
                | "reset-size"
                | "ideographic"
                | "alphabetic"
                | "hanging"
                | "mathematical"
                | "central"
                | "middle"
                | "text-after-edge"
                | "text-before-edge"
        ),
        "alignment-baseline" => matches!(
            v,
            "baseline"
                | "before-edge"
                | "text-before-edge"
                | "middle"
                | "central"
                | "after-edge"
                | "text-after-edge"
                | "ideographic"
                | "alphabetic"
                | "hanging"
                | "mathematical"
        ),
        "letter-spacing" | "word-spacing" if v == "normal" => true,
        "stroke-linecap" => matches!(v, "butt" | "round" | "square"),
        "stroke-linejoin" => matches!(v, "miter" | "round" | "bevel"),
        "display" => matches!(v, "inline" | "none"),
        "visibility" => matches!(v, "visible" | "hidden"),
        "font-style" => matches!(v, "normal" | "italic"),
        "font-weight" => matches!(
            v,
            "normal"
                | "bold"
                | "100"
                | "200"
                | "300"
                | "400"
                | "500"
                | "600"
                | "700"
                | "800"
                | "900"
        ),
        "font-family" => {
            svgtypes::parse_font_families(v).is_ok_and(|families| !families.is_empty())
        }
        "fr" => {
            let length = v
                .parse::<svgtypes::Length>()
                .map_err(|_| SvgError::Invalid)?;
            if length.number != 0.0 {
                return Err(unsupported("nonzero radial focal radius"));
            }
            true
        }
        "offset" => v.parse::<svgtypes::Length>().is_ok_and(|l| {
            l.number.is_finite()
                && matches!(
                    l.unit,
                    svgtypes::LengthUnit::None | svgtypes::LengthUnit::Percent
                )
        }),
        "text-anchor" => matches!(v, "start" | "middle" | "end"),
        "direction" => matches!(v, "ltr" | "rtl"),
        "unicode-bidi" => matches!(v, "normal" | "embed" | "bidi-override"),
        "gradientUnits" => matches!(v, "userSpaceOnUse" | "objectBoundingBox"),
        "spreadMethod" => matches!(v, "pad" | "reflect" | "repeat"),
        "preserveAspectRatio" => v.parse::<svgtypes::AspectRatio>().is_ok(),
        "transform" | "gradientTransform" => {
            let t = v
                .parse::<svgtypes::Transform>()
                .map_err(|_| SvgError::Invalid)?;
            [t.a, t.b, t.c, t.d, t.e, t.f].iter().all(|x| x.is_finite())
        }
        "d" => {
            for segment in svgtypes::PathParser::from(v) {
                let segment = segment.map_err(|_| SvgError::Invalid)?;
                use svgtypes::PathSegment::*;
                let finite = match segment {
                    MoveTo { x, y, .. } | LineTo { x, y, .. } | SmoothQuadratic { x, y, .. } => {
                        [x, y].into_iter().all(finite_coordinate)
                    }
                    HorizontalLineTo { x, .. } => finite_coordinate(x),
                    VerticalLineTo { y, .. } => finite_coordinate(y),
                    CurveTo {
                        x1,
                        y1,
                        x2,
                        y2,
                        x,
                        y,
                        ..
                    } => [x1, y1, x2, y2, x, y].into_iter().all(finite_coordinate),
                    SmoothCurveTo { x2, y2, x, y, .. } => {
                        [x2, y2, x, y].into_iter().all(finite_coordinate)
                    }
                    Quadratic { x1, y1, x, y, .. } => {
                        [x1, y1, x, y].into_iter().all(finite_coordinate)
                    }
                    EllipticalArc {
                        rx,
                        ry,
                        x_axis_rotation,
                        x,
                        y,
                        ..
                    } => [rx, ry, x_axis_rotation, x, y]
                        .into_iter()
                        .all(finite_coordinate),
                    ClosePath { .. } => true,
                };
                if !finite {
                    return Err(SvgError::Invalid);
                }
                *segments = segments.checked_add(1).ok_or(SvgError::Limit)?;
                if *segments > limits.max_path_segments {
                    return Err(SvgError::Limit);
                }
            }
            true
        }
        "points" | "viewBox" | "rotate" => {
            let numbers = svgtypes::NumberListParser::from(v)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| SvgError::Invalid)?;
            !numbers.is_empty()
                && numbers.iter().all(|n| n.is_finite())
                && match name {
                    "viewBox" => numbers.len() == 4 && numbers[2] > 0.0 && numbers[3] > 0.0,
                    "points" => numbers.len() % 2 == 0,
                    _ => true,
                }
        }
        "opacity" | "fill-opacity" | "stroke-opacity" | "stop-opacity" | "stroke-miterlimit" => {
            v.parse::<f64>().is_ok_and(f64::is_finite)
        }
        _ => {
            let lengths = svgtypes::LengthListParser::from(v)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| SvgError::Invalid)?;
            let list = name == "stroke-dasharray"
                || (matches!(tag, "text" | "tspan") && matches!(name, "x" | "y" | "dx" | "dy"));
            let nonnegative = matches!(
                name,
                "width"
                    | "height"
                    | "r"
                    | "rx"
                    | "ry"
                    | "fr"
                    | "stroke-width"
                    | "font-size"
                    | "markerWidth"
                    | "markerHeight"
                    | "stroke-dasharray"
            );
            !lengths.is_empty()
                && (list || lengths.len() == 1)
                && lengths
                    .iter()
                    .all(|l| finite_coordinate(l.number) && (!nonnegative || l.number >= 0.0))
        }
    };
    if valid {
        Ok(())
    } else {
        Err(SvgError::Invalid)
    }
}
