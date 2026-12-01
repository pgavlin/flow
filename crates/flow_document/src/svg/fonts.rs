use super::{SvgError, usvg};

/// Explicit SVG font names and deterministic fallback order. All names refer only
/// to registered font bytes; no ambient font collection is consulted.
#[derive(Clone, Debug, PartialEq)]
pub struct SvgFontEnvironment {
    pub default_family: String,
    pub serif: String,
    pub sans_serif: String,
    pub monospace: String,
    pub cursive: String,
    pub fantasy: String,
    pub fallbacks: Vec<String>,
}
impl SvgFontEnvironment {
    pub fn new(default_family: impl Into<String>) -> Self {
        let name = default_family.into();
        Self {
            default_family: name.clone(),
            serif: name.clone(),
            sans_serif: name.clone(),
            monospace: name.clone(),
            cursive: name.clone(),
            fantasy: name.clone(),
            fallbacks: vec![name],
        }
    }
    pub(crate) fn configure(&self, db: &mut usvg::fontdb::Database) -> Result<(), SvgError> {
        for family in [
            &self.default_family,
            &self.serif,
            &self.sans_serif,
            &self.monospace,
            &self.cursive,
            &self.fantasy,
        ]
        .into_iter()
        .chain(self.fallbacks.iter())
        {
            if !db
                .faces()
                .any(|f| f.families.iter().any(|(name, _)| name == family))
            {
                return Err(SvgError::Fonts);
            }
        }
        db.set_serif_family(&self.serif);
        db.set_sans_serif_family(&self.sans_serif);
        db.set_monospace_family(&self.monospace);
        db.set_cursive_family(&self.cursive);
        db.set_fantasy_family(&self.fantasy);
        Ok(())
    }
    pub(super) fn resolver(&self) -> usvg::FontResolver<'static> {
        let names = self.fallbacks.clone();
        let fallbacks = self.fallbacks.clone();
        let default_family = self.default_family.clone();
        usvg::FontResolver {
            select_font: Box::new(move |font, db| {
                let mut families: Vec<_> = font
                    .families()
                    .iter()
                    .map(|family| match family {
                        usvg::FontFamily::Named(name) => usvg::fontdb::Family::Name(name),
                        usvg::FontFamily::Serif => usvg::fontdb::Family::Serif,
                        usvg::FontFamily::SansSerif => usvg::fontdb::Family::SansSerif,
                        usvg::FontFamily::Monospace => usvg::fontdb::Family::Monospace,
                        usvg::FontFamily::Cursive => usvg::fontdb::Family::Cursive,
                        usvg::FontFamily::Fantasy => usvg::fontdb::Family::Fantasy,
                    })
                    .collect();
                families.extend(names.iter().map(|s| usvg::fontdb::Family::Name(s)));
                families.push(usvg::fontdb::Family::Name(&default_family));
                db.query(&usvg::fontdb::Query {
                    families: &families,
                    weight: usvg::fontdb::Weight(font.weight()),
                    stretch: font.stretch().into(),
                    style: font.style().into(),
                })
            }),
            select_fallback: Box::new(move |c, excluded, db| {
                let base = excluded.first().and_then(|id| db.face(*id));
                for name in &fallbacks {
                    let families = [usvg::fontdb::Family::Name(name)];
                    let id = db.query(&usvg::fontdb::Query {
                        families: &families,
                        weight: base.map(|f| f.weight).unwrap_or_default(),
                        stretch: base.map(|f| f.stretch).unwrap_or_default(),
                        style: base.map(|f| f.style).unwrap_or_default(),
                    })?;
                    if excluded.contains(&id) {
                        continue;
                    }
                    let covered = db
                        .with_face_data(id, |bytes, index| {
                            let font = skrifa::FontRef::from_index(bytes, index).ok()?;
                            skrifa::charmap::Charmap::new(&font).map(c)
                        })
                        .flatten()
                        .is_some();
                    if covered {
                        return Some(id);
                    }
                }
                None
            }),
        }
    }
}
