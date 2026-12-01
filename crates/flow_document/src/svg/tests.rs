use super::*;

fn svg(body: &str) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20">{body}</svg>"#)
}
fn prepare(body: &str) -> Result<PreparedSvg, SvgError> {
    PreparedSvg::prepare(&svg(body), &[], "unused")
}

#[test]
fn structural_and_value_errors_fail_instead_of_being_ignored() {
    for body in [
        "<svg/>",
        "<rect><circle/></rect>",
        "<tspan>orphan</tspan>",
        "<g><defs/></g>",
        "<rect d=\"M0 0\"/>",
        "<path d=\"M0 0 Lbad\"/>",
        "<rect width=\"NaN\"/>",
        "<rect width=\"calc(2px)\"/>",
        "<rect fill-rule=\"bad\"/>",
        "<rect opacity=\"infinity\"/>",
        "<rect transform=\"bad(3)\"/>",
        "<rect id=\"a\"/><circle id=\"a\"/>",
        "<rect id=\"\"/>",
        "<rect id=\"a b\"/>",
        "bare text",
        "<rect xmlns=\"urn:foreign\"/>",
    ] {
        assert!(prepare(body).is_err(), "accepted {body}");
    }
}

#[test]
fn namespaced_names_are_compared_by_expanded_name() {
    let source = r#"<s:svg xmlns:s="http://www.w3.org/2000/svg" xmlns:unused="urn:unused" width="40" height="20"><s:rect width="10" height="10"/></s:svg>"#;
    assert!(PreparedSvg::prepare(source, &[], "unused").is_ok());
    assert!(prepare(r#"<rect xmlns:x="urn:x" x:width="10"/>"#).is_err());
}

#[test]
fn gradient_references_are_local_and_typed() {
    let defs = r##"<defs><linearGradient id="paint"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs>"##;
    let image = prepare(&format!(
        r#"{defs}<rect width="40" height="20" fill="url(#paint)"/>"#
    ))
    .unwrap();
    let pixels = image.rasterize(40, 20).unwrap();
    assert!(pixels.pixels()[0] > pixels.pixels()[2]);
    let right = &pixels.pixels()[39 * 4..][..4];
    assert!(right[2] > right[0]);
    for paint in [
        "url(#missing)",
        "url(/etc/passwd)",
        "url(https://example.test/a)",
        "url(data:image/svg+xml,x)",
        "url(#paint) red",
    ] {
        assert!(
            prepare(&format!(r#"{defs}<rect fill="{paint}"/>"#)).is_err(),
            "{paint}"
        );
    }
    assert!(prepare(r#"<rect id="paint"/><rect fill="url(#paint)"/>"#).is_err());
}

#[test]
fn opacity_is_applied_to_the_group_not_each_child() {
    let image = prepare(r#"<g opacity="0.5"><rect width="30" height="20" fill="red"/><rect x="10" width="30" height="20" fill="red"/></g>"#).unwrap();
    let pixels = image.rasterize(40, 20).unwrap();
    assert_eq!(pixels.pixels()[3], pixels.pixels()[20 * 4 + 3]);
}

#[test]
fn budgets_are_host_configurable_in_both_directions() {
    let source = svg(r#"<rect width="40" height="20"/>"#);
    let low = SvgLimits {
        max_source_bytes: source.len() - 1,
        ..Default::default()
    };
    assert!(matches!(
        PreparedSvg::prepare_with_limits(&source, &[], "unused", low),
        Err(SvgError::Limit)
    ));
    let small = SvgLimits {
        max_raster_axis: 16,
        max_raster_pixels: 64,
        ..Default::default()
    };
    let image = PreparedSvg::prepare_with_limits(&source, &[], "unused", small).unwrap();
    let pixels = image.rasterize(400, 200).unwrap();
    assert!(u64::from(pixels.width()) * u64::from(pixels.height()) <= 64);
    let larger = SvgLimits {
        max_raster_axis: 3000,
        max_raster_pixels: 4_500_000,
        ..Default::default()
    };
    let image = PreparedSvg::prepare_with_limits(&source, &[], "unused", larger).unwrap();
    assert_eq!(image.rasterize(3000, 1500).unwrap().width(), 3000);
    assert_eq!(image.intrinsic_size(), (40.0, 20.0));
}

#[test]
fn node_path_and_gradient_budgets_are_checked() {
    for (body, limits) in [
        (
            "<rect/>",
            SvgLimits {
                max_nodes: 1,
                ..Default::default()
            },
        ),
        (
            "<g><rect/></g>",
            SvgLimits {
                max_depth: 2,
                ..Default::default()
            },
        ),
        (
            "<path d=\"M0 0L1 1L2 2\"/>",
            SvgLimits {
                max_path_segments: 1,
                ..Default::default()
            },
        ),
        (
            "<defs><linearGradient><stop/><stop/></linearGradient></defs>",
            SvgLimits {
                max_gradient_stops: 1,
                ..Default::default()
            },
        ),
    ] {
        assert!(
            PreparedSvg::prepare_with_limits(&svg(body), &[], "unused", limits).is_err(),
            "{body}"
        );
    }
}

#[test]
fn initial_viewport_is_explicit() {
    let image = PreparedSvg::prepare(
        r#"<svg xmlns="http://www.w3.org/2000/svg"/>"#,
        &[],
        "unused",
    )
    .unwrap();
    assert_eq!(image.intrinsic_size(), (300.0, 150.0));
}

#[test]
fn static_css_cascade_and_escapes() {
    let image = prepare(r##"<style>rect { fill: blue } .a { fill: red !important } #box { fill: green } .a > .b { stroke: blue }</style><g class="a"><rect id="box" class="a b" width="40" height="20" style="fill:yellow"/></g>"##).unwrap();
    assert_eq!(
        &image.rasterize(40, 20).unwrap().pixels()[(10 * 40 + 10) * 4..][..3],
        &[255, 0, 0]
    );
    let image = prepare(
        r##"<style>.\61 { f\69 ll: r\65 d }</style><rect class="a" width="40" height="20"/>"##,
    )
    .unwrap();
    assert_eq!(
        &image.rasterize(40, 20).unwrap().pixels()[..3],
        &[255, 0, 0]
    );
    assert!(prepare(r#"<style>.missing { fill: url(https://example.test/a) }</style>"#).is_err());
    assert!(prepare(r#"<style>.missing { unsupported: 3 }</style>"#).is_err());
    for css in [
        "@import 'x';",
        "rect:hover {fill:red}",
        "rect + rect {fill:red}",
        "rect {fill:var(--x)}",
        "rect {fill:red; broken}",
        "rect, {fill:red}",
        "rect {width:20px}",
    ] {
        assert!(
            prepare(&format!("<style>{css}</style><rect/>")).is_err(),
            "{css}"
        );
    }
}

#[test]
fn marker_and_clipping_are_rendered_and_references_are_typed() {
    let body = r##"<defs><marker id="arrow" viewBox="0 0 10 10" refX="10" refY="5" markerWidth="6" markerHeight="6" orient="auto"><path d="M0 0L10 5L0 10Z" fill="red"/></marker><clipPath id="cut"><rect width="20" height="20"/></clipPath></defs><rect width="40" height="20" fill="blue" clip-path="url(#cut)"/><path d="M5 10H35" stroke="red" marker-end="url(#arrow)"/>"##;
    let image = prepare(body).unwrap().rasterize(40, 20).unwrap();
    assert!(image.pixels()[35 * 4] > 0 || image.pixels()[(10 * 40 + 34) * 4] > 0);
    assert_eq!(image.pixels()[(19 * 40 + 39) * 4 + 3], 0);
    for body in [
        r#"<defs><marker id="a"><g marker-end="url(#a)"/></marker></defs>"#,
        r#"<defs><clipPath id="a"><rect clip-path="url(#a)"/></clipPath></defs>"#,
        r#"<defs><marker id="a"/></defs><rect fill="url(#a)"/>"#,
        r#"<defs><linearGradient id="a"/></defs><rect clip-path="url(#a)"/>"#,
        r#"<defs><clipPath id="a"><text>bad</text></clipPath></defs>"#,
    ] {
        assert!(prepare(body).is_err(), "{body}");
    }
}

#[test]
fn explicit_generic_mappings_and_fallback_order_ignore_registration_order() {
    let charter = FontResource::from_bytes(Arc::from(crate::test_fonts::fixture("charter.ttf")));
    let mono = FontResource::from_bytes(Arc::from(crate::test_fonts::fixture("fira-code.ttf")));
    let mut env = SvgFontEnvironment::new("Charter");
    env.monospace = "Fira Code".into();
    env.fallbacks = vec!["Fira Code".into(), "Charter".into()];
    let render = |family: &str, fonts: &[FontResource]| {
        let source = svg(&format!(
            r#"<text x="1" y="15" font-size="12" font-family="{family}">Hello</text>"#
        ));
        PreparedSvg::prepare_with_environment(&source, fonts, &env, SvgLimits::default())
            .unwrap()
            .rasterize(40, 20)
            .unwrap()
            .pixels()
            .to_vec()
    };
    let fonts = [charter.clone(), mono.clone()];
    assert_eq!(render("monospace", &fonts), render("Fira Code", &fonts));
    assert_eq!(render("Missing", &fonts), render("Fira Code", &fonts));
    assert_eq!(
        render("Missing", &fonts),
        render("Missing", &[mono, charter])
    );
    let mut invalid = env.clone();
    invalid.serif = "Not registered".into();
    assert!(matches!(
        PreparedSvg::prepare_with_environment(
            &svg("<text>x</text>"),
            &fonts,
            &invalid,
            SvgLimits::default()
        ),
        Err(SvgError::Fonts)
    ));
}

#[test]
fn encoded_fragments_and_css_urls_are_normalized() {
    let body = r##"<defs><linearGradient id="paint"><stop offset="0" stop-color="red"/></linearGradient></defs><style>rect {fill: u\72 l("#%70aint")}</style><rect width="40" height="20"/>"##;
    let source = svg(body);
    validation::validate(&source, &SvgLimits::default()).expect("raw validation");
    let direct = css::declarations(r##"fill: u\72 l("#%70aint")"##).unwrap();
    assert_eq!(direct[0].value, "url(\"#%70aint\")", "direct");
    let rules = css::stylesheet(r##"rect {fill: u\72 l("#%70aint")}"##).expect("stylesheet");
    assert_eq!(rules[0].declarations[0].value, "url(\"#%70aint\")");
    validation::value(
        "rect",
        "fill",
        &rules[0].declarations[0].value,
        &mut 0,
        &SvgLimits::default(),
        &mut Vec::new(),
    )
    .expect("value");
    let styled = cascade::normalize(&source, &SvgLimits::default()).expect("cascade");
    validation::validate(&styled, &SvgLimits::default()).expect("styled validation");
    let resolved = sizing::resolve_root_defaults(&styled).expect("sizing");
    assert!(
        usvg::Tree::from_str(&resolved, &usvg::Options::default()).is_ok(),
        "{resolved}"
    );
    assert_eq!(
        &prepare(body).unwrap().rasterize(40, 20).unwrap().pixels()[..3],
        &[255, 0, 0]
    );
    assert!(prepare(r#"<rect fill="url(#%xx)"/>"#).is_err());
}

#[test]
fn hidden_overridden_and_unused_input_is_still_validated() {
    for body in [
        r#"<rect display="none" onclick="bad()"/>"#,
        r#"<rect fill="bad" style="fill:red"/>"#,
        r#"<style>.missing {fill:url(#missing)}</style>"#,
        r#"<style>rect {fill:red}</style><rect fill="bad"/>"#,
        r#"<defs><clipPath><g><text>not geometric</text></g></clipPath></defs>"#,
        r#"<style>* {unsupported:1}</style>"#,
    ] {
        assert!(prepare(body).is_err(), "{body}");
    }
    assert!(
        PreparedSvg::prepare(
            r#"<!DOCTYPE svg><svg xmlns="http://www.w3.org/2000/svg"/>"#,
            &[],
            "unused"
        )
        .is_err()
    );
}

#[test]
fn css_marker_dash_and_scratch_limits_are_configurable() {
    let css = svg("<style>rect {fill:red}</style><rect/>");
    assert!(
        PreparedSvg::prepare_with_limits(
            &css,
            &[],
            "unused",
            SvgLimits {
                max_css_rules: 0,
                ..Default::default()
            }
        )
        .is_err()
    );
    let dash = svg(r#"<path d="M0 0L40 20" stroke="red" stroke-dasharray="0.000001 0.000001"/>"#);
    assert!(matches!(
        PreparedSvg::prepare(&dash, &[], "unused"),
        Err(SvgError::Limit)
    ));
    let marker = svg(
        r##"<defs><marker id="m"><path d="M0 0L1 1L2 0Z"/></marker></defs><path d="M0 0L40 20" marker-end="url(#m)"/>"##,
    );
    assert!(
        PreparedSvg::prepare_with_limits(
            &marker,
            &[],
            "unused",
            SvgLimits {
                max_references: 1,
                ..Default::default()
            }
        )
        .is_err()
    );
    let image = PreparedSvg::prepare_with_limits(
        &svg(r#"<g opacity="0.5"><rect width="40" height="20"/></g>"#),
        &[],
        "unused",
        SvgLimits {
            max_intermediate_bytes: 1024,
            ..Default::default()
        },
    )
    .unwrap();
    let pixels = image.rasterize(4000, 2000).unwrap();
    assert!(pixels.width() < 40);
    assert_eq!(image.intrinsic_size(), (40.0, 20.0));
}

#[test]
fn supported_geometry_gradient_and_presentation_vocabulary() {
    for body in [
        r#"<rect x="1" y="1" width="20" height="10" rx="2" ry="2" transform="translate(1 1)" fill-rule="evenodd" stroke="red" stroke-width="1" stroke-linecap="round" stroke-linejoin="bevel" stroke-miterlimit="4" stroke-dasharray="2 1" stroke-dashoffset="-1" paint-order="stroke fill markers"/>"#,
        r#"<circle cx="10" cy="10" r="5"/><ellipse cx="20" cy="10" rx="8" ry="3"/><line x1="0" y1="0" x2="20" y2="20" stroke="blue"/><polyline points="0,0 5,8 20,0"/><polygon points="0,0 5,8 20,0"/>"#,
        r##"<defs><radialGradient id="r" cx="50%" cy="50%" r="50%" fx="25%" fy="25%" fr="0" gradientUnits="objectBoundingBox" gradientTransform="rotate(5)" spreadMethod="reflect"><stop offset="0%" stop-color="red" stop-opacity="0.5"/><stop offset="100%" stop-color="blue"/></radialGradient></defs><rect width="40" height="20" fill="url(#r)"/>"##,
        r#"<g id="group" class="a b" xml:lang="en" color="red" fill="currentColor" opacity="0.8" display="inline" visibility="visible"><title>Example</title><desc>Static geometry</desc><rect width="10" height="10"/></g>"#,
        r#"<defs><clipPath id="c" clipPathUnits="objectBoundingBox"><g transform="translate(0 0)" clip-rule="evenodd"><rect width="1" height="1"/></g></clipPath></defs><rect width="10" height="10" clip-path="url(#c)"/>"#,
    ] {
        prepare(body)
            .unwrap_or_else(|e| panic!("{body}: {e}"))
            .rasterize(40, 20)
            .unwrap();
    }
    assert!(matches!(
        prepare(r#"<defs><radialGradient fr="1"/></defs>"#),
        Err(SvgError::Unsupported(_))
    ));
}

#[test]
fn css_initial_inherit_unset_and_source_order() {
    let image = prepare(r##"<style>.a {fill:blue} .a {fill:red} .child {fill:inherit} .initial {fill:initial} .unset {fill:unset}</style><g fill="green"><rect class="a" width="10" height="20"/><rect class="child" x="10" width="10" height="20"/><rect class="initial" x="20" width="10" height="20"/><rect class="unset" x="30" width="10" height="20"/></g>"##).unwrap().rasterize(40,20).unwrap();
    for (x, color) in [
        (5, [255, 0, 0]),
        (15, [0, 128, 0]),
        (25, [0, 0, 0]),
        (35, [0, 128, 0]),
    ] {
        assert_eq!(&image.pixels()[(10 * 40 + x) * 4..][..3], &color);
    }
}

#[test]
fn text_presentation_and_xml_metadata_use_registered_fonts() {
    let font = FontResource::from_bytes(Arc::from(crate::test_fonts::fixture("charter.ttf")));
    let source = svg(
        r#"<text x="1" y="15" dx="0" dy="0" rotate="0" xml:space="preserve" xml:lang="en" font-family="Charter" font-size="12" font-weight="400" font-style="normal" text-anchor="start" letter-spacing="0" word-spacing="0" dominant-baseline="alphabetic" alignment-baseline="baseline" direction="ltr" unicode-bidi="normal">A<tspan dx="1">B</tspan></text>"#,
    );
    let pixels = PreparedSvg::prepare(&source, &[font], "Charter")
        .unwrap()
        .rasterize(40, 20)
        .unwrap();
    assert!(pixels.pixels().chunks_exact(4).any(|p| p[3] != 0));
}

#[test]
fn css_keyword_case_and_nested_function_rejection() {
    let image = prepare(r#"<rect width="40" height="20" style="color:RED; fill:CURRENTCOLOR"/>"#)
        .unwrap()
        .rasterize(40, 20)
        .unwrap();
    assert_eq!(&image.pixels()[..3], &[255, 0, 0]);
    let nested = format!(
        "<rect style=\"fill:{}0{}\"/>",
        "rgb(".repeat(2000),
        ")".repeat(2000)
    );
    assert!(prepare(&nested).is_err());
    for source in [
        r#"<?xml version="1.0" encoding="UTF-16"?><svg xmlns="http://www.w3.org/2000/svg"/>"#,
        r#"<?xml version="1.1"?><svg xmlns="http://www.w3.org/2000/svg"/>"#,
    ] {
        assert!(PreparedSvg::prepare(source, &[], "unused").is_err());
    }
}

#[test]
fn cascade_work_expansion_values_and_text_are_configurable() {
    let limited = |body: &str, limits: SvgLimits| {
        PreparedSvg::prepare_with_environment(
            &svg(body),
            &[],
            &SvgFontEnvironment::new("Charter"),
            limits,
        )
    };
    let body = format!(
        r#"<g font-family="{}">{}</g>"#,
        "a".repeat(2000),
        "<rect width=\"1\" height=\"1\"/>".repeat(64)
    );
    assert!(matches!(
        limited(
            &body,
            SvgLimits {
                max_css_work: 4096,
                ..Default::default()
            }
        ),
        Err(SvgError::Limit)
    ));
    limited(&body, SvgLimits::default()).unwrap();
    let body = format!(
        "<style>.missing {}{{fill:red}}</style>{}<rect class=\"x\" width=\"1\" height=\"1\"/>{}",
        ".x ".repeat(6),
        "<g class=\"x\">".repeat(12),
        "</g>".repeat(12)
    );
    assert!(matches!(
        limited(
            &body,
            SvgLimits {
                max_css_work: 256,
                ..Default::default()
            }
        ),
        Err(SvgError::Limit)
    ));
    limited(&body, SvgLimits::default()).unwrap();
    assert!(matches!(
        limited(
            "<rect/>",
            SvgLimits {
                max_expanded_source_bytes: 1,
                ..Default::default()
            }
        ),
        Err(SvgError::Limit)
    ));
    let body = format!("<style>g{{font-family:{}}}</style><g/>", "a".repeat(6000));
    assert!(matches!(
        limited(&body, SvgLimits::default()),
        Err(SvgError::Limit)
    ));
    limited(
        &body,
        SvgLimits {
            max_css_value_bytes: 7000,
            ..Default::default()
        },
    )
    .unwrap();
    let source = svg("<text y=\"15\">123456789</text>");
    let fonts = [crate::test_fonts::charter_regular()];
    assert!(matches!(
        PreparedSvg::prepare_with_environment(
            &source,
            &fonts,
            &SvgFontEnvironment::new("Charter"),
            SvgLimits {
                max_text_characters: 8,
                ..Default::default()
            }
        ),
        Err(SvgError::Limit)
    ));
    PreparedSvg::prepare_with_environment(
        &source,
        &fonts,
        &SvgFontEnvironment::new("Charter"),
        SvgLimits {
            max_text_characters: 9,
            ..Default::default()
        },
    )
    .unwrap();
}
