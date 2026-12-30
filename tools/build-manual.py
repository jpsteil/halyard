#!/usr/bin/env python3
"""Make docs/manual.pdf from docs/manual.md. Needs LibreOffice.

With --pictures, take the pictures again first, from the demo system.
Halyard carries the PDF inside it, so build this before Halyard."""
import base64, hashlib, os, pathlib, re, struct, subprocess, sys, tempfile
from xml.sax.saxutils import escape

root = pathlib.Path(__file__).resolve().parent.parent
docs = root / "docs"
if "--pictures" in sys.argv:
    subprocess.run(["cargo", "test", "--lib", "manual_pictures", "--", "--ignored"], cwd=root, check=True, env={**os.environ, "HALYARD_SHOTS": str(docs / "pictures")})
source = (docs / "manual.md").read_bytes()

def spans(s):
    """Bold, code and escaped asterisks."""
    out = ""
    for part in re.split(r"(\*\*.+?\*\*|`[^`]+`)", s):
        if part.startswith("**"): out += f'<text:span text:style-name="Bold">{escape(part[2:-2])}</text:span>'
        elif part.startswith("`"): out += f'<text:span text:style-name="Code">{escape(part[1:-1])}</text:span>'
        else: out += escape(part.replace("\\*", "*"))
    return out
def para(style, s): return f'<text:p text:style-name="{style}">{s}</text:p>'

body, contents, tables = [], [], 0
lines = source.decode().split("\n")
i = 0
while i < len(lines):
    l = lines[i]; i += 1
    if not l.strip(): continue
    if l.startswith("```"):
        code = []
        while not lines[i].startswith("```"): code.append(lines[i]); i += 1
        i += 1
        body.append(para("Block", "<text:line-break/>".join(re.sub(" {2,}", lambda m: f'<text:s text:c="{len(m[0])}"/>', escape(c)) for c in code)))
    elif m := re.match(r"(#+) (.*)", l):
        n = len(m[1])
        if n == 1:
            icon = base64.b64encode((root / "assets/icon.png").read_bytes()).decode()
            body.append(para("Cover", f'<draw:frame draw:style-name="Inline" text:anchor-type="as-char" svg:width="2.4cm" svg:height="2.4cm"><draw:image><office:binary-data>{icon}</office:binary-data></draw:image></draw:frame>') + para("Title", escape(m[2])))
        else:
            if n == 2:
                if not contents: body.append("CONTENTS")
                contents.append(m[2])
            mark = f"h{len(contents)}"
            inner = f'<text:bookmark-start text:name="{mark}"/>{spans(m[2])}<text:bookmark-end text:name="{mark}"/>' if n == 2 else spans(m[2])
            body.append(f'<text:h text:style-name="H{n}" text:outline-level="{n - 1}">{inner}</text:h>')
    elif m := re.match(r"!\[(.*)\]\((.*)\)", l):
        data = (docs / "pictures" / m[2]).read_bytes()
        w, h = struct.unpack(">II", data[16:24])
        body.append(para("Picture", f'<draw:frame draw:style-name="Inline" text:anchor-type="as-char" svg:width="16.5cm" svg:height="{16.5 * h / w:.2f}cm"><draw:image><office:binary-data>{base64.b64encode(data).decode()}</office:binary-data></draw:image><svg:title>{escape(m[1])}</svg:title></draw:frame>'))
    elif l.startswith("|"):
        rows = [l]
        while lines[i].startswith("|"): rows.append(lines[i]); i += 1
        rows = [[c.strip() for c in r.strip("|").split("|")] for r in rows if not r.startswith("| ---")]
        tables += 1
        wide = {2: ("Wide1", "Wide2"), 3: ("Third",) * 3}[len(rows[0])]
        row = lambda r, s: "<table:table-row table:style-name=\"Row\">" + "".join(f'<table:table-cell table:style-name="{s}Cell" office:value-type="string">{para(s, spans(c))}</table:table-cell>' for c in r) + "</table:table-row>"
        body.append(f'<table:table table:name="T{tables}" table:style-name="Table">' + "".join(f'<table:table-column table:style-name="{w}"/>' for w in wide) + "<table:table-header-rows>" + row(rows[0], "Head") + "</table:table-header-rows>" + "".join(row(r, "Item") for r in rows[1:]) + "</table:table>" + para("Gap", ""))
    elif l.startswith("- "):
        items = [l[2:]]
        while lines[i].startswith("- "): items.append(lines[i][2:]); i += 1
        body.append('<text:list text:style-name="Bullets">' + "".join(f"<text:list-item>{para('Bullet', spans(x))}</text:list-item>" for x in items) + "</text:list>")
    else:
        # What leads into a table, list or example stays on its page.
        after = next((x for x in lines[i:] if x.strip()), "")
        body.append(para("Lead" if after.startswith(("| ", "- ", "```")) else "Text", spans(l)))
listing = para("ContentsHead", "Contents") + "".join(para("Contents", f'<text:a xlink:type="simple" xlink:href="#h{n}" text:style-name="Internet_20_link" text:visited-style-name="Visited_20_Internet_20_Link">{escape(c)}<text:tab/><text:bookmark-ref text:reference-format="page" text:ref-name="h{n}">0</text:bookmark-ref></text:a>') for n, c in enumerate(contents, 1))

def style(name, p="", t="", family="paragraph", extra=""):
    return f'<style:style style:name="{name}" style:family="{family}" {extra}>' + (f"<style:paragraph-properties {p}/>" if p and not p.startswith("<") else p) + (f"<style:text-properties {t}/>" if t else "") + "</style:style>"
sans, medium, mono, ink, dim, accent = 'style:font-name="Fira Sans"', 'style:font-name="Fira Sans Medium"', 'style:font-name="Fira Mono"', 'fo:color="#1d2733"', 'fo:color="#5b6672"', 'fo:color="#b4531c"'
cell = lambda name, bg: f'<style:style style:name="{name}Cell" style:family="table-cell"><style:table-cell-properties fo:padding="0.13cm" fo:border-bottom="0.5pt solid #d5d9de" {bg}/></style:style>'
column = lambda name, w: f'<style:style style:name="{name}" style:family="table-column"><style:table-column-properties style:column-width="{w}cm"/></style:style>'
styles = "".join([
    style("Text", 'fo:margin-bottom="0.24cm" fo:line-height="135%" fo:orphans="2" fo:widows="2"', f'{sans} {ink} fo:font-size="10.5pt" fo:language="en" fo:country="US"'),
    style("Lead", 'fo:margin-bottom="0.24cm" fo:line-height="135%" fo:keep-with-next="always"', f'{sans} {ink} fo:font-size="10.5pt"'),
    style("Cover", 'fo:margin-top="0.4cm" fo:margin-bottom="0.3cm"'), style("Title", 'fo:margin-bottom="0.25cm"', f'{medium} {ink} fo:font-size="30pt"'),
    style("H2", 'fo:margin-top="0.6cm" fo:margin-bottom="0.2cm" fo:keep-with-next="always"', f'{medium} {accent} fo:font-size="18pt"'),
    style("H3", 'fo:margin-top="0.4cm" fo:margin-bottom="0.12cm" fo:keep-with-next="always"', f'{medium} {ink} fo:font-size="12.5pt"'),
    style("ContentsHead", 'fo:margin-top="0.7cm" fo:margin-bottom="0.2cm"', f'{medium} {ink} fo:font-size="12.5pt"'),
    style("Contents", '<style:paragraph-properties fo:margin-bottom="0.12cm"><style:tab-stops><style:tab-stop style:position="16.5cm" style:type="right" style:leader-style="dotted" style:leader-text="."/></style:tab-stops></style:paragraph-properties>', f'{sans} {ink} fo:font-size="10.5pt"'),
    style("Block", 'fo:margin-top="0.05cm" fo:margin-bottom="0.35cm" fo:padding="0.25cm" fo:background-color="#f2f4f6" fo:border="0.5pt solid #d5d9de" fo:line-height="130%" fo:keep-together="always"', f'{mono} {ink} fo:font-size="9pt"'),
    style("Picture", 'fo:margin-top="0.1cm" fo:margin-bottom="0.35cm" fo:keep-with-next="always"'), style("Gap", 'fo:margin-bottom="0.1cm"', 'fo:font-size="5pt"'),
    style("Head", 'fo:keep-with-next="always"', f'{medium} {dim} fo:font-size="9.5pt"'), style("Item", 'fo:line-height="120%"', f'{sans} {ink} fo:font-size="10pt"'),
    style("Bullet", 'fo:margin-bottom="0.08cm" fo:line-height="130%"', f'{sans} {ink} fo:font-size="10.5pt"'), style("Foot", 'fo:text-align="end"', f'{sans} {dim} fo:font-size="9pt"'),
    style("Bold", t=medium, family="text"), style("Code", t=f'{mono} fo:font-size="9pt"', family="text"),
    '<style:style style:name="Inline" style:family="graphic"><style:graphic-properties style:vertical-pos="top" style:vertical-rel="baseline" fo:border="none"/></style:style>',
    '<style:style style:name="Table" style:family="table"><style:table-properties style:width="16.5cm" table:align="left" fo:margin-bottom="0.15cm" style:may-break-between-rows="false"/></style:style>', '<style:style style:name="Row" style:family="table-row"><style:table-row-properties fo:keep-together="always"/></style:style>',
    column("Wide1", 6.8), column("Wide2", 9.7), column("Third", 5.5), cell("Head", ""), cell("Item", ""),
    '<text:list-style style:name="Bullets"><text:list-level-style-bullet text:level="1" text:bullet-char="•"><style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="listtab" text:list-tab-stop-position="0.8cm" fo:text-indent="-0.4cm" fo:margin-left="0.8cm"/></style:list-level-properties></text:list-level-style-bullet></text:list-style>',
    # Letter, as Halyard itself uses unless told otherwise.
    '<style:page-layout style:name="Page"><style:page-layout-properties fo:page-width="21.59cm" fo:page-height="27.94cm" fo:margin-top="2cm" fo:margin-bottom="1.4cm" fo:margin-left="2.545cm" fo:margin-right="2.545cm"/><style:footer-style><style:header-footer-properties fo:min-height="0.9cm" fo:margin-top="0.4cm"/></style:footer-style></style:page-layout>'])
# LibreOffice underlines links in blue unless its own styles for them say otherwise.
links = "".join(style(n, t=ink + ' style:text-underline-style="none"', family="text") for n in ("Internet_20_link", "Visited_20_Internet_20_Link"))
names = "office text style draw svg:urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0 fo:urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0 table meta dc:http://purl.org/dc/elements/1.1/ xlink:http://www.w3.org/1999/xlink".split()
spaces = " ".join(f'xmlns:{n.split(":", 1)[0]}="{n.split(":", 1)[1] if ":" in n else {"draw": "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"}.get(n, f"urn:oasis:names:tc:opendocument:xmlns:{n}:1.0")}"' for n in names)
fonts = "".join(f'<style:font-face style:name="{f}" svg:font-family="\'{f}\'"/>' for f in ("Fira Sans", "Fira Sans Medium", "Fira Mono"))
document = f'''<?xml version="1.0" encoding="UTF-8"?><office:document {spaces} office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.text"><office:meta><dc:title>Halyard manual</dc:title></office:meta><office:font-face-decls>{fonts}</office:font-face-decls><office:styles>{links}</office:styles><office:automatic-styles>{styles}</office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="Page"><style:footer>{para("Foot", 'Halyard manual &#160; <text:page-number text:select-page="current">1</text:page-number>')}</style:footer></style:master-page></office:master-styles><office:body><office:text>{"".join(body).replace("CONTENTS", listing, 1)}</office:text></office:body></office:document>'''

with tempfile.TemporaryDirectory() as t:
    t = pathlib.Path(t)
    (t / "manual.fodt").write_text(document)
    # The same fonts as Halyard, without installing them.
    (t / "fonts.conf").write_text(f'<?xml version="1.0"?><!DOCTYPE fontconfig SYSTEM "fonts.dtd"><fontconfig><include ignore_missing="yes">/etc/fonts/fonts.conf</include><dir>{escape(str(root / "assets"))}</dir><cachedir>{t}/cache</cachedir></fontconfig>')
    subprocess.run(["libreoffice", f"-env:UserInstallation=file://{t}/profile", "--headless", "--convert-to", "pdf:writer_pdf_Export", "--outdir", t, t / "manual.fodt"], check=True, env={**os.environ, "FONTCONFIG_FILE": str(t / "fonts.conf")}, timeout=120)
    # A test compares this with manual.md, so the two can't drift apart.
    (docs / "manual.pdf").write_bytes((t / "manual.pdf").read_bytes() + f"% manual.md {hashlib.sha256(source).hexdigest()}\n".encode())
print("Made docs/manual.pdf")
