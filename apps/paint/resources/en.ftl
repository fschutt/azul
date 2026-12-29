# AzPaint's words in English (src/l10n.rs). Every key the source names is here and in de.ftl.

## AzPaint

azpaint-menu-edit = Edit
azpaint-undo = Undo
azpaint-redo = Redo
azpaint-menu-file = File
azpaint-shortcut-import = Import a picture to paint over
azpaint-shortcut-export-png = Export as PNG
azpaint-shortcut-export-svg = Export as SVG
azpaint-about-summary = Drawing app supporting mouse, touch, and stylus pressure/tilt/twist with brush and metaball strokes, image import, and PNG/SVG export.
azpaint-effect-metaballs = Metaballs
azpaint-effect-brush = Brush
azpaint-header = { $count ->
    [one] AzPaint  ·  { $count } stroke  ·  Effect: { $effect }
   *[other] AzPaint  ·  { $count } strokes  ·  Effect: { $effect }
 }
azpaint-no-pen = Pen: none in proximity (hover the stylus to see live values)
azpaint-import-image-menu = Import image…
azpaint-export-png = Export PNG
azpaint-drawing = Drawing
azpaint-export-svg = Export SVG
azpaint-clear = Clear
azpaint-menu-view = View
azpaint-toggle-effect = Toggle effect (Brush / Metaballs)
azpaint-menu-help = Help
azpaint-settings = Settings…
azpaint-about = About AzPaint
azpaint-metaballs-mode = Metaballs mode
azpaint-normal-mode = Normal paint mode
azpaint-mit-license = MIT license
azpaint-import-image = Import image
azpaint-import-failed = This picture could not be opened. AzPaint reads PNG, JPEG, WebP, GIF, BMP and TIFF.
azpaint-earlier-kept = An earlier drawing is kept: { $file }
azpaint-autosave-picture = The picture under this drawing could not be read.
azpaint-export-failed = The drawing could not be exported: { $why }
azpaint-not-encoded = The drawing could not be encoded.
azpaint-pen = Pen: tilt { $x }° / { $y }°, twist { $twist }°
azpaint-pen-eraser = Eraser
