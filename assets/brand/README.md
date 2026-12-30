# Forge Digest Branding

The **Merge Bell** shows two Git branches joining at one orange clapper.
It represents the single notification Forge Digest sends for activity
across multiple projects.

## Choosing an Icon

| [Transparent PNG](forge-digest-forge-avatar-transparent-512.png) | [Light PNG](forge-digest-forge-avatar-light-512.png) |
| :---: | :---: |
| <img src="forge-digest-forge-avatar-transparent-512.png" width="160" alt=""> | <img src="forge-digest-forge-avatar-light-512.png" width="160" alt=""> |
| Use on light and dark themes. | Use for a forge avatar with a fixed background. |

Both PNGs are 512 × 512 px. The [project README](../../README.md) displays
the transparent version at 160 px. Keep the two branch nodes open and the
entire clapper visible, even in a circular crop.

## Reproducing the PNGs

Edit the [SVG source](forge-digest-forge-icon.svg). It is self-contained.
Keep its colors and dimensions in sync with the
[CSS specification](forge-digest-forge-icon-tokens.css).

Run this from the repository root to replace both PNGs. The development
container provides GdkPixbuf with SVG support and ImageMagick 7.

```sh
./scripts/in-container sh -ec '
base=assets/brand/forge-digest-forge
gdk-pixbuf-thumbnailer -s 512 "$base-icon.svg" "$base-avatar-transparent-512.png"
magick "$base-avatar-transparent-512.png" -background "#F6F6F7" \
  -alpha remove -alpha off -strip "PNG24:$base-avatar-light-512.png"
'
```

Check that the visible mark measures 392 × 410 px in the transparent PNG
and stays aligned in the opaque version. Preview both at 32, 64, 128, 160,
256 and 512 px with square, rounded and circular crops.

## License

The original artwork and its exports use the project's [MIT License](../../LICENSE).
The icon contains no fonts or third-party artwork.
