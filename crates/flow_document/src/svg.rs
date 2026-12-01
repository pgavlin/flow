//! Retained SVG preparation and bounded CPU rasterization.
//!
//! Unsupported features are rejected explicitly. No files, URLs, or system fonts are acquired.
//!
//! Implements the static vocabulary, author CSS cascade, local gradients,
//! markers, clipping, explicit fonts, and retained rasterization described in
//! `docs/svg.md`. Unsupported upstream features fail explicitly:
//! radial gradients with nonzero focal radius are not supported by tiny-skia.
//!
//! Limits cover source/CSS, marker and dash expansion, normalized geometry,
//! raster dimensions, and a conservative isolation-surface reservation. They
//! are not a total-process-memory guarantee for upstream parser/font scratch.
//! Cache ownership and external resource protocols belong to callers.

use crate::{images::ImagePixels, text::FontResource};
use resvg::{tiny_skia, usvg};
use std::sync::Arc;

/// Host-selected preparation and raster limits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SvgLimits {
    pub max_source_bytes: usize,
    pub max_expanded_source_bytes: usize,
    pub max_text_characters: usize,
    pub max_css_value_bytes: usize,
    /// Selector operations and bytes copied/validated by the author cascade.
    pub max_css_work: usize,
    pub max_nodes: u32,
    pub max_depth: u32,
    pub max_fonts: usize,
    pub max_font_bytes: usize,
    pub max_intrinsic_axis: f32,
    pub max_raster_axis: u32,
    pub max_raster_pixels: u64,
    pub max_path_segments: usize,
    pub max_gradient_stops: usize,
    pub max_total_gradient_stops: usize,
    pub max_references: usize,
    pub max_css_bytes: usize,
    pub max_css_rules: usize,
    pub max_css_selectors: usize,
    pub max_css_declarations: usize,
    pub max_intermediate_bytes: usize,
    pub max_dash_segments: usize,
    pub max_coordinate: f32,
}

impl Default for SvgLimits {
    fn default() -> Self {
        Self {
            max_source_bytes: 1024 * 1024,
            max_expanded_source_bytes: 4 * 1024 * 1024,
            max_text_characters: 4096,
            max_css_value_bytes: 4096,
            max_css_work: 4_000_000,
            max_nodes: 4096,
            max_depth: 16,
            max_fonts: 64,
            max_font_bytes: 32 * 1024 * 1024,
            max_intrinsic_axis: 1_000_000.0,
            max_raster_axis: 2048,
            max_raster_pixels: 4 * 1024 * 1024,
            max_path_segments: 100_000,
            max_gradient_stops: 256,
            max_total_gradient_stops: 4096,
            max_references: 4096,
            max_css_bytes: 128 * 1024,
            max_css_rules: 1024,
            max_css_selectors: 2048,
            max_css_declarations: 8192,
            max_intermediate_bytes: 32 * 1024 * 1024,
            max_dash_segments: 100_000,
            max_coordinate: 1_000_000.0,
        }
    }
}

/// Failure to prepare or rasterize the supported inert SVG profile.
#[derive(Debug, thiserror::Error)]
pub enum SvgError {
    #[error("SVG exceeds resource limits")]
    Limit,
    #[error("invalid SVG")]
    Invalid,
    #[error("unsupported SVG construct: {0}")]
    Unsupported(String),
    #[error("invalid SVG font environment")]
    Fonts,
}

/// Immutable normalized vectors. Raster dimensions never change intrinsic size.
///
/// Font resources are resolved during preparation; prepare again if fonts change.
/// Cache owners must bound the number of retained resources as well as variants.
pub struct PreparedSvg {
    tree: usvg::Tree,
    limits: SvgLimits,
}

impl PreparedSvg {
    /// Prepares host-supplied or generated markup, without a synthetic URL.
    ///
    /// `default_family` must name a supplied font when text is present. Generic
    /// families all map to that family; system font discovery is never enabled.
    pub fn prepare(
        source: &str,
        fonts: &[FontResource],
        default_family: &str,
    ) -> Result<Self, SvgError> {
        Self::prepare_with_limits(source, fonts, default_family, SvgLimits::default())
    }

    /// Prepares SVG with explicit host budgets.
    pub fn prepare_with_limits(
        source: &str,
        fonts: &[FontResource],
        default_family: &str,
        limits: SvgLimits,
    ) -> Result<Self, SvgError> {
        Self::prepare_with_environment(
            source,
            fonts,
            &SvgFontEnvironment::new(default_family),
            limits,
        )
    }

    /// Prepares with explicit default/generic families and ordered fallbacks.
    pub fn prepare_with_environment(
        source: &str,
        fonts: &[FontResource],
        environment: &SvgFontEnvironment,
        limits: SvgLimits,
    ) -> Result<Self, SvgError> {
        let mut db = usvg::fontdb::Database::new();
        let font_bytes = fonts.iter().try_fold(0usize, |sum, font| {
            sum.checked_add(font.bytes().len()).ok_or(SvgError::Limit)
        })?;
        if font_bytes > limits.max_font_bytes || fonts.len() > limits.max_fonts {
            return Err(SvgError::Limit);
        }
        for font in fonts {
            let before = db.len();
            db.load_font_source(usvg::fontdb::Source::Binary(font.backing()));
            if db.len() == before {
                return Err(SvgError::Fonts);
            }
        }
        if !fonts.is_empty() {
            environment.configure(&mut db)?;
        }
        Self::prepare_with_database(source, environment, limits, Arc::new(db))
    }

    pub(crate) fn prepare_with_database(
        source: &str,
        environment: &SvgFontEnvironment,
        limits: SvgLimits,
        db: Arc<usvg::fontdb::Database>,
    ) -> Result<Self, SvgError> {
        if !limits.max_intrinsic_axis.is_finite()
            || limits.max_intrinsic_axis <= 0.0
            || !limits.max_coordinate.is_finite()
            || limits.max_coordinate <= 0.0
        {
            return Err(SvgError::Limit);
        }
        if source.len() > limits.max_source_bytes {
            return Err(SvgError::Limit);
        }
        let has_text = validate(source, &limits)?;
        let styled = cascade::normalize(source, &limits)?;
        let mut expanded_limits = limits;
        expanded_limits.max_source_bytes = limits.max_expanded_source_bytes;
        validate(&styled, &expanded_limits)?;
        validation::marker_work(&styled, &limits)?;
        if has_text && db.is_empty() {
            return Err(SvgError::Fonts);
        }
        let options = usvg::Options {
            font_family: environment.default_family.clone(),
            font_resolver: environment.resolver(),
            fontdb: db,
            max_depth: limits.max_depth,
            default_size: usvg::Size::from_wh(300.0, 150.0).unwrap(),
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_data: Box::new(|_, _, _| None),
                resolve_string: Box::new(|_, _| None),
            },
            ..Default::default()
        };
        // usvg's default_size does not resolve absent root attributes itself.
        // Supply explicit fallback attributes without changing source vocabulary.
        let resolved = sizing::resolve_root_defaults(&styled)?;
        let tree = usvg::Tree::from_str(&resolved, &options).map_err(|_| SvgError::Invalid)?;
        let size = tree.size();
        if !size.width().is_finite()
            || !size.height().is_finite()
            || size.width().max(size.height()) > limits.max_intrinsic_axis
        {
            return Err(SvgError::Limit);
        }
        let mut segments = 0;
        validate_normalized(tree.root(), &mut segments, &limits)?;
        for clip in tree.clip_paths() {
            validate_normalized(clip.root(), &mut segments, &limits)?;
        }
        Ok(Self { tree, limits })
    }

    /// Intrinsic dimensions in CSS pixels, independent of raster resolution.
    pub fn intrinsic_size(&self) -> (f32, f32) {
        (self.tree.size().width(), self.tree.size().height())
    }

    /// Rasterizes to the requested bounding box, preserving aspect ratio and
    /// capping allocation. At extreme zoom the caller can enlarge these pixels.
    pub(crate) fn raster_scratch_bytes(&self, width: u32, height: u32) -> Result<usize, SvgError> {
        let (_, _, scale) = self.raster_plan(width, height)?;
        Ok(scratch_bytes(self.tree.root(), scale as f64).ceil() as usize)
    }

    pub fn raster_size(&self, width: u32, height: u32) -> Result<(u32, u32), SvgError> {
        self.raster_plan(width, height).map(|(w, h, _)| (w, h))
    }

    fn raster_plan(&self, width: u32, height: u32) -> Result<(u32, u32, f32), SvgError> {
        if width == 0 || height == 0 {
            return Err(SvgError::Invalid);
        }
        if self.limits.max_raster_axis == 0 || self.limits.max_raster_pixels == 0 {
            return Err(SvgError::Limit);
        }
        let (iw, ih) = self.intrinsic_size();
        let mut scale = (width as f64 / iw as f64)
            .min(height as f64 / ih as f64)
            .min(self.limits.max_raster_axis as f64 / iw.max(ih) as f64)
            .min((self.limits.max_raster_pixels as f64 / (iw as f64 * ih as f64)).sqrt());
        // Budget actual transformed layer extents, not a worst-case full-canvas
        // layer for every group. The latter unnecessarily capped ordinary SVGs
        // below even their intrinsic resolution.
        let budget = self.limits.max_intermediate_bytes as f64;
        for _ in 0..32 {
            let needed = scratch_bytes(self.tree.root(), scale);
            if needed <= budget {
                break;
            }
            scale *= (budget / needed).sqrt() * 0.99;
        }
        if scale <= 0.0 || scratch_bytes(self.tree.root(), scale) > budget {
            return Err(SvgError::Limit);
        }
        let w = (iw as f64 * scale)
            .floor()
            .clamp(1.0, self.limits.max_raster_axis as f64) as u32;
        let h = (ih as f64 * scale)
            .floor()
            .clamp(1.0, self.limits.max_raster_axis as f64) as u32;
        if u64::from(w) * u64::from(h) > self.limits.max_raster_pixels
            || (w as usize)
                .checked_mul(h as usize)
                .and_then(|n| n.checked_mul(4))
                .is_none()
        {
            return Err(SvgError::Limit);
        }
        if !(scale as f32).is_finite() || scale as f32 <= 0.0 {
            return Err(SvgError::Limit);
        }
        Ok((w, h, scale as f32))
    }

    pub fn rasterize(&self, width: u32, height: u32) -> Result<ImagePixels, SvgError> {
        let (w, h, scale) = self.raster_plan(width, height)?;
        let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or(SvgError::Limit)?;
        resvg::render(
            &self.tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        // tiny-skia stores premultiplied channels; ImagePixels uses straight RGBA.
        for pixel in pixmap.data_mut().chunks_exact_mut(4) {
            let alpha = u32::from(pixel[3]);
            if alpha != 0 {
                for channel in &mut pixel[..3] {
                    *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
        }
        ImagePixels::from_rgba(w, h, pixmap.take()).ok_or(SvgError::Limit)
    }
}

// resvg keeps an isolated RGBA layer live while painting its children.
// Afterwards clipping temporarily adds one RGBA pixmap and one alpha mask.
// Nested clip definitions, masks, filters, and patterns are forbidden by policy.
fn scratch_bytes(group: &usvg::Group, scale: f64) -> f64 {
    let mut child_peak = 0.0f64;
    for node in group.children() {
        let needed = match node {
            usvg::Node::Group(g) => scratch_bytes(g, scale),
            usvg::Node::Text(t) => scratch_bytes(t.flattened(), scale),
            _ => 0.0,
        };
        child_peak = child_peak.max(needed);
    }
    if !group.should_isolate() {
        return child_peak;
    }
    let Some(bounds) = group.abs_layer_bounding_box() else {
        return 0.0;
    };
    // resvg rounds extents and expands antialiasing bounds by two pixels
    // on each side; six covers fractional-coordinate rounding as well.
    let area = (bounds.width() as f64 * scale + 6.0).ceil()
        * (bounds.height() as f64 * scale + 6.0).ceil();
    let clip_peak = if group.clip_path().is_some() {
        5.0 * area
    } else {
        0.0
    };
    4.0 * area + child_peak.max(clip_peak)
}

fn validate_normalized(
    group: &usvg::Group,
    segments: &mut usize,
    limits: &SvgLimits,
) -> Result<(), SvgError> {
    for node in group.children() {
        match node {
            usvg::Node::Group(group) => validate_normalized(group, segments, limits)?,
            usvg::Node::Text(text) => validate_normalized(text.flattened(), segments, limits)?,
            usvg::Node::Path(path) => {
                let bounds = path.data().bounds();
                if let Some(bounds) = bounds.transform(path.abs_transform()) {
                    if [bounds.left(), bounds.top(), bounds.right(), bounds.bottom()]
                        .iter()
                        .any(|n| !n.is_finite() || n.abs() > limits.max_coordinate)
                    {
                        return Err(SvgError::Limit);
                    }
                } else {
                    return Err(SvgError::Invalid);
                }
                if let Some(stroke) = path.stroke()
                    && (!stroke.width().get().is_finite()
                        || stroke.width().get() > limits.max_coordinate)
                {
                    return Err(SvgError::Limit);
                }
                if let Some(dashes) = path.stroke().and_then(|s| s.dasharray()) {
                    let min = dashes.iter().copied().filter(|n| *n > 0.0).reduce(f32::min);
                    if let Some(min) = min {
                        let upper_length = (bounds.width() as f64 + bounds.height() as f64)
                            * 3.0
                            * path.data().segments().count() as f64;
                        if upper_length / min as f64 * 2.0 > limits.max_dash_segments as f64 {
                            return Err(SvgError::Limit);
                        }
                    }
                }
                *segments = segments
                    .checked_add(path.data().segments().count())
                    .ok_or(SvgError::Limit)?;
                if *segments > limits.max_path_segments {
                    return Err(SvgError::Limit);
                }
            }
            usvg::Node::Image(_) => return Err(SvgError::Unsupported("image".into())),
        }
    }
    Ok(())
}

mod fonts;
pub use fonts::SvgFontEnvironment;
mod cascade;
mod css;
mod sizing;
mod validation;
use validation::validate;

#[cfg(test)]
#[path = "svg/tests.rs"]
mod profile_tests;

#[cfg(test)]
mod tests {
    use super::*;
    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="5"><rect width="10" height="5" fill="#ff0000" fill-opacity="0.5"/></svg>"##;

    #[test]
    fn retained_vectors_preserve_geometry_and_straight_alpha() {
        let svg = PreparedSvg::prepare(SVG, &[], "unused").unwrap();
        for (w, h) in [(20, 10), (200, 100)] {
            let pixels = svg.rasterize(w, h).unwrap();
            assert_eq!((pixels.width(), pixels.height()), (w, h));
            assert_eq!(pixels.pixels()[0], 255);
            assert!((127..=128).contains(&pixels.pixels()[3]));
            assert_eq!(svg.intrinsic_size(), (10.0, 5.0));
        }
    }

    #[test]
    fn text_requires_explicit_fonts() {
        let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="30"><text x="2" y="20">Hello</text></svg>"#;
        assert!(matches!(
            PreparedSvg::prepare(source, &[], "Charter"),
            Err(SvgError::Fonts)
        ));
        let font = FontResource::from_bytes(Arc::from(crate::test_fonts::fixture("charter.ttf")));
        let svg = PreparedSvg::prepare(source, &[font], "Charter").unwrap();
        let pixels = svg.rasterize(100, 30).unwrap();
        assert!(pixels.pixels().chunks_exact(4).any(|p| p[3] != 0));
    }

    #[test]
    fn source_and_depth_are_bounded() {
        assert!(matches!(
            PreparedSvg::prepare(
                &" ".repeat(SvgLimits::default().max_source_bytes + 1),
                &[],
                "unused"
            ),
            Err(SvgError::Limit)
        ));
        let source = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg">{}{}</svg>"#,
            "<g>".repeat(20),
            "</g>".repeat(20)
        );
        assert!(matches!(
            PreparedSvg::prepare(&source, &[], "unused"),
            Err(SvgError::Limit)
        ));
        assert!(
            PreparedSvg::prepare(
                r#"<!DOCTYPE svg [<!ENTITY x "x">]><svg xmlns="http://www.w3.org/2000/svg"/>"#,
                &[],
                "unused"
            )
            .is_err()
        );
    }

    #[test]
    fn extreme_zoom_is_capped() {
        let svg = PreparedSvg::prepare(SVG, &[], "unused").unwrap();
        let pixels = svg.rasterize(u32::MAX, u32::MAX).unwrap();
        assert_eq!((pixels.width(), pixels.height()), (2048, 1024));
        assert!(svg.rasterize(0, 10).is_err());
    }

    #[test]
    fn rejects_active_and_unimplemented_constructs() {
        for content in [
            "<script/>",
            "<foreignObject/>",
            "<animate/>",
            "<use href=\"#a\"/>",
            "<image href=\"/etc/passwd\"/>",
            "<rect onclick=\"x()\"/>",
            "<rect fill=\"url(file:///x)\"/>",
            "<filter/>",
        ] {
            let source = format!(r#"<svg xmlns="http://www.w3.org/2000/svg">{content}</svg>"#);
            assert!(
                PreparedSvg::prepare(&source, &[], "unused").is_err(),
                "{content}"
            );
        }
    }
}
