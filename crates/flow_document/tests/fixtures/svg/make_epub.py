"""Rebuild the self-contained example-reader SVG fixture (stdlib only)."""
from pathlib import Path
from zipfile import ZipFile, ZipInfo, ZIP_STORED

root = Path(__file__).resolve().parent
files = {
    "mimetype": b"application/epub+zip",
    "META-INF/container.xml": b'''<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OPS/book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>''',
    "OPS/book.opf": b'''<package version="3.0" unique-identifier="id" xmlns="http://www.idpf.org/2007/opf"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">flow-static-svg-fixture</dc:identifier><dc:title>Flow static SVG</dc:title><dc:language>en</dc:language><meta property="dcterms:modified">2026-01-01T00:00:00Z</meta></metadata><manifest><item id="chapter" href="chapter.xhtml" media-type="application/xhtml+xml" properties="svg"/><item id="diagram" href="static-profile.svg" media-type="image/svg+xml"/><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/></manifest><spine><itemref idref="chapter"/></spine></package>''',
    "OPS/chapter.xhtml": b'''<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Static SVG images</title></head><body><h1 id="start">Static SVG images</h1><p>CSS, explicit fonts, gradients, markers, clipping, and group opacity.</p><p><img src="static-profile.svg" alt="Three connected stages, a clipped gradient, and translucent circles."/></p><p>Click the diagram to inspect it in the media lightbox.</p><p><img src="static-profile.svg" alt="The same diagram loaded again."/></p></body></html>''',
    "OPS/nav.xhtml": b'''<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Contents</title></head><body><nav epub:type="toc"><ol><li><a href="chapter.xhtml#start">Static SVG images</a></li></ol></nav></body></html>''',
    "OPS/static-profile.svg": (root / "static-profile.svg").read_bytes(),
}
with ZipFile(root / "reader.epub", "w", compression=ZIP_STORED) as archive:
    for name, data in files.items():
        entry = ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
        entry.compress_type = ZIP_STORED
        entry.external_attr = 0o100644 << 16
        archive.writestr(entry, data)
