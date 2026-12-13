# Moltis Desktop disk image

The release and packaging test use the same Finder window. The build copies
these two files into the volume before signing, so it can run without a GUI.

- `background.png` is a 1280 × 800 image at 144 dpi. It uses the sunrise from
  `../app/mods/onboarding/art/summary-light.png`. Keep the arrow centered at
  (320, 177) in points. Finder draws the icons and their labels.
- `Finder.dsstore` is a portable Finder layout saved as `.DS_Store` on the
  volume. Its icon view uses a 640 × 400 window, 120-point icons, 13-point
  labels and no automatic arrangement. The centers of `Moltis Desktop.app`
  and `Applications` are (154, 177) and (486, 177). The background alias
  resolves to `/.background.png` on the volume named `Moltis Desktop`.

To change the layout, edit a copy of the template with a DS_Store editor.
Keep the background alias volume-relative and avoid saving local paths or
machine identifiers. Run `./scripts/test-desktop-dmg.sh` and open a newly
packaged image in Finder to check the label contrast and drag direction.
