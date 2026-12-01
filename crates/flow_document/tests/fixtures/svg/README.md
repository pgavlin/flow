# Static SVG reader fixtures

- `static-profile.svg`: static-profile diagram with CSS, Literata text, linear
  gradients, markers, clipping, and group opacity. No scripts or external loads.
- `reader.md`: desktop fixture referencing the neighboring SVG twice.
- `reader.epub`: self-contained fixture for desktop **and browser upload**, using
  a publication-bound SVG resource. Uses the reader's explicitly bundled fonts.

From the repository root:

```sh
cargo run --locked --manifest-path examples/reader/Cargo.toml -- crates/flow_document/tests/fixtures/svg/reader.md
cargo run --locked --manifest-path examples/reader/Cargo.toml -- crates/flow_document/tests/fixtures/svg/reader.epub
```

For the browser example, upload `reader.epub`. Uploading `reader.md` cannot grant
access to the neighboring SVG file; this is the reader's normal host policy.

Check text, gradient colors, arrowheads, rounded clipping, and uniform opacity
across the overlapping circles. Click the diagram to inspect it in the existing
media lightbox; Escape returns to document flow. The engine retains the SVG
source and prepared vectors. Zooming selects local higher-resolution raster tiers
up to configured physical-axis and allocation limits, without host pixel requests;
nearby gestures reuse the current tier. The default maximum physical axis is
2,048 pixels. `ImageResourceOptions` / `SvgLimits` configure retention and rendering.

Rebuild the deterministic EPUB after changing the SVG:

```sh
python3 crates/flow_document/tests/fixtures/svg/make_epub.py
```

The reader's SVG resource tests load both fixtures without a window, exercise
publication scoping and encoded-source replies, verify local raster upgrades,
and reject unsafe sources and obsolete acquisition replies. Engine tests also
cover generated bindings, trimming, pinned allocations, shared-context eviction,
fractional metadata, and font changes.
