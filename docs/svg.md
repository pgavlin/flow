# flow static SVG

flow static SVG is an image-resource format owned and maintained by flow. It
uses SVG's drawing semantics, restricted to a self-contained static vocabulary.
It describes an illustration, not a browser DOM or application UI.

This document defines the vocabulary and authoring rules for version 1 by
reference to SVG, listing only the subset and flow-specific restrictions. Like
[flow semantic XHTML](semantic-xhtml.md), it specifies content structure, shared
attributes, specialized element rules, references, and unsupported content.
Unlike semantic XHTML's readable-content recovery, unsupported SVG fails the
whole image: dropping drawing operations could change an illustration's meaning.

## 1. Definition and normative references

Flow SVG is a restricted, static subset of [SVG 2](https://www.w3.org/TR/SVG2/).
SVG 2 defines syntax, rendering, inheritance, geometry, text, and coordinate
systems **except for the restrictions and overrides below**. This document does
not introduce alternative SVG drawing semantics.

Supporting specifications:

- [XML 1.0, fifth edition](https://www.w3.org/TR/2008/REC-xml-20081126/)
- [CSS Syntax 3](https://www.w3.org/TR/css-syntax-3/)
- [Selectors 3](https://www.w3.org/TR/selectors-3/)
- [CSS Color 3](https://www.w3.org/TR/css-color-3/)
- [CSS Cascade 3](https://www.w3.org/TR/css-cascade-3/)

MUST, MUST NOT, SHOULD, and MAY are normative. The allowlists are exhaustive.
An SVG feature being valid in SVG 2 does not make it valid in Flow SVG.

A conforming consumer MUST either prepare the complete accepted resource or
report failure. It MUST NOT accept unsupported input by silently omitting it.
Validation MUST cover hidden content, unused definitions, and unmatched CSS.
An upstream parser/rasterizer's behavior does not override this contract.

## 2. XML envelope

A minimal document is:

```xml
<svg xmlns="http://www.w3.org/2000/svg" width="160" height="80"
     viewBox="0 0 160 80">
  <title>Two connected steps</title>
  <rect x="10" y="20" width="50" height="40" fill="#dcecff"/>
  <path d="M60 40 H100" fill="none" stroke="#222" stroke-width="2"/>
  <rect x="100" y="20" width="50" height="40" fill="#dcecff"/>
</svg>
```

This is a separate resource referenced by a semantic XHTML `img`, not inline
SVG inside the semantic XHTML vocabulary. The enclosing document supplies image
alternative text; SVG `title` and `desc` do not replace the document's `alt`.

Input MUST be UTF-8 XML 1.0 with one `svg` document element in the namespace
`http://www.w3.org/2000/svg`. All elements MUST use that namespace. Namespace
prefix spelling is immaterial; default and prefixed SVG names are equivalent.
Unused namespace declarations are allowed, but names in other namespaces are
not, except the XML attributes expressly listed below.

An XML declaration, comments, CDATA, predefined entities, and numeric character
references are allowed. DTDs, entity declarations, processing instructions other
than the XML declaration, and compressed SVGZ input MUST be rejected.

Whitespace-only text nodes are allowed between elements. Other character data
is allowed only within `text`, `tspan`, `style`, `title`, and `desc`.

## 3. Element and child allowlist

The following table gives allowed **element children**. Character data follows
section 2. `shapes` is shorthand for `path`, `rect`, `circle`, `ellipse`, `line`,
`polyline`, and `polygon`; it is not an element name. `descriptions` means
`title` and `desc`.

| Element | Allowed element children |
| --- | --- |
| Root `svg` | `g`, shapes, `text`, `defs`, `style`, descriptions |
| `g` | `g`, shapes, `text`, descriptions |
| `defs` | `linearGradient`, `radialGradient`, `marker`, `clipPath`, descriptions |
| `text` | `tspan`, descriptions |
| `tspan` | `tspan` |
| `linearGradient`, `radialGradient` | `stop`, descriptions |
| `marker` | `g`, shapes, descriptions |
| `clipPath` | `g`, shapes, descriptions |
| shapes, `stop`, `style`, `title`, `desc` | None |

The descendants of `marker` and `clipPath` MUST obey their context restrictions
in sections 4 and 6 even through groups. Definitions MUST be direct children of
`defs`; `defs` and `style` MUST be direct children of the root. Nested `svg`
viewports are excluded.

## 4. Attribute allowlist

Unless qualified below, attribute names are unqualified and case-sensitive.
Each element admits only its row plus the stated shared attributes.

**Shared attributes:** `id`, `class`, `xml:lang` on every allowed element.
`id` MUST be nonempty and contain no XML whitespace. IDs MUST be unique.
`class` is a whitespace-separated token list. `xml:lang` follows XML/SVG.
`style` is allowed only on elements that admit presentation properties below.
`xml:space` with value `default` or `preserve` is allowed on `text` and `tspan`.
`xml:base` is prohibited.

| Element | Additional non-presentation attributes |
| --- | --- |
| `svg` | `version` (only `2.0` or `1.1`), `width`, `height`, `viewBox`, `preserveAspectRatio` |
| `g` | `transform` |
| `path` | `d`, `transform` |
| `rect` | `x`, `y`, `width`, `height`, `rx`, `ry`, `transform` |
| `circle` | `cx`, `cy`, `r`, `transform` |
| `ellipse` | `cx`, `cy`, `rx`, `ry`, `transform` |
| `line` | `x1`, `y1`, `x2`, `y2`, `transform` |
| `polyline`, `polygon` | `points`, `transform` |
| `text` | `x`, `y`, `dx`, `dy`, `rotate`, `transform` |
| `tspan` | `x`, `y`, `dx`, `dy`, `rotate` |
| `linearGradient` | `x1`, `y1`, `x2`, `y2`, `gradientUnits`, `gradientTransform`, `spreadMethod` |
| `radialGradient` | `cx`, `cy`, `r`, `fx`, `fy`, `fr`, `gradientUnits`, `gradientTransform`, `spreadMethod` |
| `stop` | `offset` |
| `marker` | `refX`, `refY`, `markerWidth`, `markerHeight`, `markerUnits`, `orient`, `viewBox`, `preserveAspectRatio` |
| `clipPath` | `clipPathUnits`, `transform` |
| `style` | `type` (only `text/css`) |
| `defs`, `title`, `desc` | None |

Attribute syntax and enumerated values are SVG 2's for that attribute, subject
to section 5. Neither `href` nor `xlink:href` is allowed anywhere.

### Presentation properties

The following properties may appear as presentation attributes or CSS
declarations on the listed elements. This also defines the entire CSS property
allowlist. Their SVG/CSS initial values and inheritance apply.

| Set | Properties | Elements admitting the set |
| --- | --- | --- |
| Paint | `color`, `fill`, `fill-rule`, `fill-opacity`, `stroke`, `stroke-width`, `stroke-opacity`, `stroke-linecap`, `stroke-linejoin`, `stroke-miterlimit`, `stroke-dasharray`, `stroke-dashoffset`, `paint-order` | `svg`, `g`, shapes, `text`, `tspan`, `marker` |
| Visibility | `display`, `visibility`, `opacity` | `svg`, `g`, shapes, `text`, `tspan`, `marker` |
| Text | `font-family`, `font-size`, `font-weight`, `font-style`, `text-anchor`, `letter-spacing`, `word-spacing`, `dominant-baseline`, `alignment-baseline`, `direction`, `unicode-bidi` | `svg`, `g`, `text`, `tspan` |
| Markers | `marker-start`, `marker-mid`, `marker-end` | `svg`, `g`, shapes |
| Clipping | `clip-path` | `svg`, `g`, shapes, `text`, `tspan` |
| Clip geometry | `clip-rule` | `clipPath` and its descendant shapes/groups |
| Stops | `stop-color`, `stop-opacity` | `stop` |

Inside `clipPath`, only `clip-rule` presentation is allowed. Inside `marker`,
marker properties and clipping are prohibited. The `marker` element itself
also MUST NOT acquire these prohibited properties through matching CSS.
These restrictions apply to declarations even if overridden by the cascade.

## 5. Values and CSS restrictions

Values follow the referenced property/attribute grammars with these restrictions:

- All numeric values and computed geometry MUST be finite. Invalid values are
  errors, not discarded declarations or requests for defaults. SVG-defined
  clamping of syntactically valid values still applies.
- Length units are limited to unitless SVG user units, `px`, `%`, `em`, `ex`,
  `in`, `cm`, `mm`, `pt`, and `pc`, only where the underlying grammar allows.
  Angle units are unitless SVG degrees, `deg`, `rad`, `grad`, and `turn`.
- CSS-wide keywords are limited to `inherit`, `initial`, and `unset` in CSS
  declarations. `revert` and `revert-layer` are excluded.
- Colors use CSS Color 3 plus `currentColor`; no newer color functions/spaces.
- Paints are a color, `none`, or a local gradient URL. URL fallback paints,
  `context-fill`, and `context-stroke` are excluded.
- `display` is only `inline` or `none`; `visibility` is `visible` or `hidden`.
- Font size is an allowed length/percentage; font weight is `normal`, `bold`,
  or an integer 100–900 in steps of 100; font style is `normal` or `italic`.
  Relative weight and font-size keywords are excluded.
- Font family is a CSS family-name list or generic `serif`, `sans-serif`,
  `monospace`, `cursive`, or `fantasy`.
- `direction` is `ltr` or `rtl`; `unicode-bidi` is `normal`, `embed`, or
  `bidi-override`. Other bidi modes and vertical writing are excluded.
- Marker orientation admits SVG 2's `auto`, `auto-start-reverse`, or an angle.
- No CSS functions except Color 3 color functions and local `url()` references.
  In particular, no `calc()`, `var()`, or environment-dependent functions.
- No event attributes, custom/data attributes, shorthands, custom properties,
  CSS geometry properties, or CSS transforms. SVG transform attributes remain
  supported using SVG's transform-list grammar.

CSS MUST be parsed according to CSS Syntax 3, including escapes and comments;
substring matching is not a conforming validator.

Allowed selectors are Selector 3 type, universal, ID, and class selectors,
compound selectors made from those, descendant/child combinators, and selector
lists. Namespace-qualified selectors, attribute selectors, sibling combinators,
pseudo-classes, and pseudo-elements are excluded. Matching is case-sensitive.
All stylesheet declarations MUST target only elements admitting that property;
a selector that also matches an ineligible element makes the resource invalid.
A selector that matches no element is allowed, but its syntax/property/value
still MUST be supported and validated.

Stylesheets, inline declarations, and presentation attributes participate in
the standard author cascade, including specificity, source order, `!important`,
and presentation attributes' SVG-defined precedence. There are no user or
host-injected stylesheets. All at-rules are prohibited. A malformed selector,
rule, or declaration fails the resource instead of CSS error recovery silently
accepting the remainder.

## 6. Local references

References are allowed only through these properties and target types:

| Property | Target |
| --- | --- |
| `fill`, `stroke` | `linearGradient` or `radialGradient` |
| `marker-start`, `marker-mid`, `marker-end` | `marker` |
| `clip-path` | `clipPath` |

Marker/clip properties also admit `none`. URL syntax MUST decode to exactly a
fragment `#id`, with no scheme, authority, path, or query. Quoted CSS URLs and
CSS escapes are allowed. Resolve fragment percent-encoding as UTF-8; malformed
encoding or a missing/incorrectly typed target fails preparation. Lookup is in
this resource only. No host base URL participates in fragment resolution.

No gradient inheritance, `<use>`, marker recursion, or nested clipping inside
clip definitions. The full resolved reference graph MUST be acyclic and obey
section 8, including expanded rendering work.

Consumers MUST NOT access the network, filesystem, system fonts, or host loaders
during preparation/rasterization. Host acquisition of the outer SVG is separate.
Disable upstream resource resolvers as defense in depth.

For example, declare an arrow marker once and reference it on a path:

```xml
<svg xmlns="http://www.w3.org/2000/svg" width="160" height="80"
     viewBox="0 0 160 80">
  <defs>
    <marker id="arrow" viewBox="0 0 10 10" refX="10" refY="5"
            markerWidth="6" markerHeight="6" orient="auto">
      <path d="M0 0 L10 5 L0 10 Z" fill="#222"/>
    </marker>
  </defs>
  <path d="M10 40 H140" fill="none" stroke="#222" stroke-width="2"
        marker-end="url(#arrow)"/>
</svg>
```

The fragment identifies a definition in this SVG, not a target in the enclosing
reading document. It cannot cause host loading or link activation.

## 7. Host-independent interpretation

These are intentional SVG embedding/environment overrides:

- The resource is static image media. SVG objects/text are not selectable,
  focusable, linked, or interactive. Animation input is rejected, not frozen.
- CSS pixel density is 96 dpi. The initial containing viewport is 300 × 150 CSS
  pixels. Use SVG 2 sizing/viewBox rules with that viewport to resolve missing
  or relative root dimensions. Reject a non-positive final intrinsic dimension.
- Default SVG text font size is 12 CSS px. The host explicitly supplies the
  default family, mappings for all five allowed generic families, and an ordered
  fallback-family list, backed exclusively by registered font bytes.
- Text requires a usable registered font environment. Resolve requested families
  in list order, then host fallbacks in their declared order. No ambient locale
  or system-font discovery participates. Missing glyphs render the selected
  fallback face's `.notdef` glyph; never acquire another font.
- Freeze the font environment at preparation. Changes require repreparation;
  preparation-cache keys MUST include profile version and font environment.
- Resolve intrinsic dimensions once and preserve fractional CSS-pixel size.
  Raster dimensions are independent; a resolution upgrade MUST NOT alter layout.
- Output pixels use Flow's image-pixel convention. Account for the upstream
  rasterizer's premultiplied alpha when adapting pixels.

## 8. Resource policy (non-normative)

Resource budgets are consumer/host policy, not restrictions on the SVG format.
All implementation limits MUST be configurable; no default is a conformance
ceiling or minimum supported capacity. An otherwise conforming resource can
exceed a consumer's available budget.

Consumers should enforce configured budgets before expensive work or allocation
and report resource exhaustion rather than render a partial image. Policy should
bound source and expanded-source bytes, XML nodes/depth, CSS source, cascade work,
declaration sizes, text characters, paths, references, gradient stops, registered
fonts, intrinsic axes, raster dimensions/pixels, retained sources/preparations,
raster variants, pinned storage, and scratch. Consumers should also budget
transformed coordinates, dash expansion, and font-normalization work.
Source size and final pixel count alone are insufficient safety guarantees.
Where upstream APIs cannot enforce a budget, consider guards or a tighter
implementation acceptance policy before enabling that feature.

Use checked allocation arithmetic. Storage accounting should include normalized
geometry, text, definitions, and shared font storage. Cache budgets describe
cache-owned storage, not total process memory; account separately for pinned
resources and transient scratch.

At extreme zoom, cap raster resolution while preserving aspect ratio and enlarge
that raster predictably. Exceeding desired zoom resolution is not a source
failure. Resolution selection SHOULD use physical presentation size, quantized
requests, and nearby-variant reuse during gestures. These policies do not change
the intrinsic-dimension stability requirement in section 7.

## 9. Failure and conformance

A resource failing XML, vocabulary, values, reference, font-environment, or budget
validation MUST produce a structured preparation failure. Integrations MUST
present the existing image-failure state, not partial SVG success. Generated SVG
and externally acquired SVG MUST use the same profile/preparation implementation.
Publication scoping, cancellation, and stale-response rejection remain required.

A conforming implementation MUST have accepted/rejected fixtures for each
allowlist, value restriction, and reference rule; rendering
fixtures for fonts, alpha, intrinsic sizing, gradients, markers, clipping, and
group opacity; and native/WASM/headless coverage. Budget-boundary tests are
recommended for the implementation's chosen resource policy. Unsupported upstream behavior
MUST be rejected and recorded as an implementation limitation, not silently
reinterpreted as a change to this profile. SVG dependencies remain behind
`render`; model-only builds remain independent.

Features not listed above are excluded, notably scripts/events, HTML and
`foreignObject`, links, images, embedded fonts, animation, filters, masks,
patterns, blend modes, `symbol`, `switch`, and `textPath`.

Mermaid compatibility is tested against selected fixtures, not promised for all
Mermaid output. A future trusted compiler must emit SVG text labels instead of
HTML labels and normalize its output into this profile. Arbitrary external SVG
MUST NOT be silently sanitized into acceptance.

## 10. Engine resource lifecycle

Hosts acquire the outer resource; Flow validates, prepares, retains, and paints
SVG. Preparation and rasterization perform no filesystem, network, system-font,
or nested resource acquisition. The same implementation serves document flow,
headless rendering, and independently transformed media views.

### Bindings and delivery

External image bindings use scoped resource identity (namespace, address, base).
Generated SVG binds directly to a document's `ResourceId` through `register_svg`;
it requires no synthetic URL or host acquisition. Identical bytes do not bypass
namespace isolation.

Publication hosts return `PreparedResource::ImageSource(EncodedImage)` for image
metadata or pixel requests. Direct renderer/viewer hosts use
`provide_image_source` or `provide_image_bytes`; synchronous registration is
separate from asynchronous replies. Existing host-decoded metadata/pixel replies
remain supported.

Asynchronous `ImageRequest` replies carry an opaque, single-use acquisition ticket.
Only outstanding tickets for the current owner and scope are accepted.
Canceled, consumed, superseded, previous-document, and otherwise stale replies
MUST NOT replace current resources. Retry issues a new attempt; resource identity
alone never authorizes a reply.

### Metadata, preparation, and raster variants

Retained UTF-8 source permits local repreparation after font/policy changes or
preparation eviction. Prepared vectors use an immutable registered-font snapshot.
Sources, preparations, raster variants, and acquisition attempts have distinct
lifetimes. Font/policy changes invalidate incompatible preparations and rasters,
not retained sources.

Authoritative intrinsic metadata preserves fractional CSS-pixel dimensions.
Repreparation may change layout only when intrinsic dimensions actually change.
Raster upgrades, quantization, and caps MUST NOT replace source identity or
change layout geometry. Variant selection uses physical presentation size and
effective raster dimensions. A failed upgrade preserves an available preview;
failures are memoized until retry or an applicable environment change.

### Ownership and admission

`ImageResourceContext` shares admission and eviction across participating owners,
including publication foreground/background viewers. `ImageResourceOptions` and
`SvgLimits` configure policy. No global cross-publication content cache is implied.

Encoded sources are byte-accounted. Prepared trees are bounded by preparation
count and input/expanded complexity, not a claimed exact heap-byte estimate.
Pinned pixel clones retain their allocation leases after cache eviction.
Raster resampling uses admitted bounded scratch or direct/tiled painting.
Upstream parsing, shaping, and outline work do not provide a hard total-process
memory quota.

Trimming may evict raster variants and prepared trees while preserving binding
identity and authoritative metadata. Generated source remains reproducible
locally and MUST NOT fall through to host acquisition after trimming. Evicted
external sources may be reacquired with a new ticket. Document teardown releases
its ownership; surviving pinned pixels remain charged until their last lease
is released.
