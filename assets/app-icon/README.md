# Buzón app icon

**Figure:** Sir Rowland Hill (1795–1879). His 1837 pamphlet proposed a single cheap rate for a
letter anywhere in the country, paid in advance with a stamp, and the Penny Post of 1840 made it
so: the post as something everyone could send.

**Style:** the figure in flat colours, head and shoulders, with skin, hair and clothes each in
their own tones and the features in a layer of ink, in front of a postage stamp. Pure vector: no
raster, no gradients. Nodalia icon family: one historical figure per app, one treatment per suite.

**Tile:** Buzón red `#F0402F`; 512 × 512 viewBox, rounded square `rx=112`, clipped; no border or
roundel.

**Provenance:** the portrait is a photograph of Hill taken before 1879 by an uncredited
photographer, printed as the frontispiece of the *Account of the Celebration of the Jubilee of
Uniform Inland Penny Postage* (London, General Post Office, 1891), on
[Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Rowland_Hill_photo_cleaned.jpg)
(public domain: anonymous work, `PD-UK-unknown`). It was redrawn in flat pieces with
nodalia-design's `tools/app-icon`.

**Licence:** the icon made from it is licensed like the rest of Buzón, AGPL-3.0-or-later.

## Files

| File | What |
|---|---|
| `buzon-art.png` | the 1024 px artwork at full bleed |
| `buzon.svg` | the 512 master: the vector drawing in the tile clip |
| `data/icons/hicolor/scalable/apps/dev.danielmiguelt.Buzon{,.Beta}.svg` | the Linux icon on Colloid's grid: a 224 tile at 16 on a 256 canvas, radius 51.5, soft shadow |
| `data/icons/hicolor/{256x256,512x512}/apps/…png` | its renders; the 512 one is also the window icon |
| `data/icons/dev.danielmiguelt.Buzon.png` | the 192 px tile shown on the website |

## Regenerate

From a checkout of [nodalia-design](https://github.com/getnodalia/nodalia-design):

```sh
python3 tools/app-icon/apply.py buzon PATH/TO/buzon --old PATH/TO/buzon/assets/app-icon/buzon-art.png
```

It writes every file above again, each in its own format, size and grid.
