# Overlay font

The headset overlay's and the scene's text (`mod.rs`): a multi-channel signed
distance field atlas rendered from **Inter 4.1** (Regular and SemiBold) by The
Inter Project Authors, under the SIL Open Font License 1.1 (`OFL-Inter.txt`),
and from **DejaVu Sans Mono 2.37** (the monospace face, `Scene.textMono`),
under the Bitstream Vera and Arev licenses (`LICENSE-DejaVu.txt`). No font
file ships; the atlas and metrics are derived from them.

| File | What |
| --- | --- |
| `atlas.png` | RGB MSDF, 32 px per em, 4 px range |
| `metrics.rs` | per-glyph advances and boxes, pair kerning (from GPOS) |
| `OFL-Inter.txt`, `LICENSE-DejaVu.txt` | the licenses, copied from the releases |

Glyphs: U+0020–007E, U+00A0–00FF, dashes, typographic quotes, bullet,
ellipsis, guillemets, euro, arrows, minus, check mark, tabular digits, and
the `.notdef` box drawn for anything else. Lowercase `l` is Inter's tailed
form (`cv05`), to tell it from `I` and `1`.

The monospace face adds U+2190–21FF (arrows), U+2300–23FF (technical),
U+2500–25FF (box drawing, blocks, shapes), U+2600–27BF (symbols, dingbats) and
a few operators, where DejaVu has them; it has no kerning or tabular digits
(every advance is one cell).

Regenerate (fetches the pinned releases, checks their SHA-256):

```sh
tools/overlay-font/generate.sh
```

Sources: <https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip>
(`9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e`).
<https://github.com/dejavu-fonts/dejavu-fonts/releases/download/version_2_37/dejavu-fonts-ttf-2.37.zip>
(`7576310b219e04159d35ff61dd4a4ec4cdba4f35c00e002a136f00e96a908b0a`).
