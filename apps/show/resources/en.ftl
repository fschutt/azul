# AzShow's words in English (src/l10n.rs). Every key the source names is here and in de.ftl.

## AzShow

azshow-empty-title = No presentation is open
azshow-empty-detail = Start one from a theme, or open the sample deck.
azshow-new-presentation = New Presentation
azshow-presentation = Presentation
azshow-presenter-title = Presenter View - AzShow
azshow-saved = Saved
azshow-changed-elsewhere = “{ $title }” was changed on another device. Your version is now a presentation of its own.
azshow-not-saved = Not saved: { $why }
azshow-not-exported = Not exported: { $why }
azshow-opened = Opened
azshow-open-failed = Could not open the deck: { $why }
azshow-list-failed = Could not list the decks: { $why }
azshow-picture-unreadable = The picture could not be read
azshow-picture-not-stored = The picture was not stored: { $why }
azshow-shortcuts-file = File
azshow-shortcuts-slides = Slides
azshow-shortcuts-edit = Edit
azshow-shortcuts-text = Text
azshow-shortcuts-canvas = Canvas
azshow-shortcuts-show = Show
azshow-shortcut-save = Save the deck
azshow-shortcut-new = New presentation
azshow-shortcut-open = Open a presentation
azshow-shortcut-close = Close the presentation
azshow-shortcut-pdf = Export as PDF
azshow-shortcut-new-slide = New slide
azshow-shortcut-duplicate = Duplicate the selection
azshow-shortcut-undo = Undo / redo
azshow-shortcut-clipboard = Copy / cut / paste the selection
azshow-shortcut-select-all = Select every object on the slide
azshow-shortcut-group = Group / ungroup
azshow-shortcut-find = Search bar
azshow-shortcut-font = Bold / italic / underline
azshow-shortcut-nudge = Nudge the selection (Mod: finely)
azshow-shortcut-next-object = The next / previous object
azshow-shortcut-edit-text = Edit the object's text; Escape leaves it
azshow-shortcut-start = Start from the first / the current slide
azshow-shortcut-step = Next / previous step
azshow-shortcut-blank = A black / white screen
azshow-shortcut-end = End the show
azshow-about-summary = Presentation editor with slides, presenter view, shapes, speaker notes, and PDF/PowerPoint export.
azshow-monitor = Monitor { $n }
azshow-monitor-primary = { $monitor } (primary)
azshow-pdf-empty = The PDF export produced no bytes
azshow-exporting = Exporting { $name }...
azshow-picture-needs-slides = Open the Slides view to export the slide as a picture
azshow-picture-failed = The slide picture failed: { $why }
azshow-pictures = Pictures
azshow-new-presentation-made = New presentation
azshow-sample-opened = Opened the sample deck
azshow-opening = Opening { $id }
azshow-saving = Saving...
azshow-insert-picture = Insert Picture
azshow-section-n = Section { $n }
azshow-show-ended-click = End of slide show, click to exit.
azshow-show-ended = The slide show has ended.
azshow-show-end = End of slide show
azshow-presenter-current = CURRENT (slide { $n })
azshow-presenter-next = NEXT
azshow-presenter-notes = NOTES
azshow-no-notes = (no notes)
azshow-presenter-status = Elapsed { $elapsed }   Slide { $position } of { $count }
azshow-black-screen = (black screen)
azshow-white-screen = (white screen)
azshow-show-previous = Previous
azshow-show-next = Next
azshow-show-black = Black
azshow-show-end-show = End Show
azshow-slide-add-section = Add Section
azshow-slide-delete = Delete Slide
azshow-slide-duplicate = Duplicate Slide
azshow-slide-reset = Reset Slide
azshow-slide-n = Slide { $n }
azshow-slide-n-notes = Slide { $n }, in the notes
azshow-not-found = "{ $text }" was not found.
azshow-replaced = { $count ->
    [one] Replaced in { $count } place.
   *[other] Replaced in { $count } places.
 }
azshow-column-n = Column { $n }
azshow-chart-title = Chart title
azshow-text = Text
azshow-prompt-title = Click to add title
azshow-prompt-subtitle = Click to add subtitle
azshow-prompt-text = Click to add text
azshow-prompt-heading = Click to add heading
azshow-name-placeholder = { $role } placeholder
azshow-name-chart = Chart
azshow-name-group = { $count ->
    [one] Group of { $count }
   *[other] Group of { $count }
 }
azshow-role-title = Title
azshow-role-subtitle = Subtitle
azshow-role-body = Body
azshow-role-body2 = Body2
azshow-role-heading = Heading
azshow-role-heading2 = Heading2
azshow-size-widescreen-16-9 = Widescreen (16:9)
azshow-size-standard-4-3 = Standard (4:3)
azshow-shape-rectangle = Rectangle
azshow-shape-rounded-rectangle = Rounded rectangle
azshow-shape-oval = Oval
azshow-shape-triangle = Triangle
azshow-shape-line = Line
azshow-shape-arrow = Arrow
azshow-shape-diamond = Diamond
azshow-shape-chevron = Chevron
azshow-shape-line-arrow = Line Arrow
azshow-effect-appear = Appear
azshow-effect-fade = Fade
azshow-effect-fly-in = Fly In
azshow-effect-zoom = Zoom
azshow-effect-pulse = Pulse
azshow-effect-spin = Spin
azshow-effect-disappear = Disappear
azshow-effect-fade-out = Fade Out
azshow-effect-fly-out = Fly Out
azshow-layout-title-slide = Title Slide
azshow-layout-title-and-content = Title and Content
azshow-layout-section-header = Section Header
azshow-layout-two-content = Two Content
azshow-layout-comparison = Comparison
azshow-layout-title-only = Title Only
azshow-layout-blank = Blank
azshow-transition-none = None
azshow-transition-fade = Fade
azshow-transition-push = Push
azshow-transition-wipe = Wipe
azshow-transition-morph = Morph
azshow-view-flow = Flow
azshow-view-slides = Slides
azshow-view-slide-sorter = Slide Sorter
azshow-view-notes-page = Notes Page
azshow-backstage-info = Info
azshow-backstage-new = New
azshow-backstage-open = Open
azshow-backstage-save = Save
azshow-backstage-export = Export
azshow-backstage-template = Template
azshow-backstage-close = Close
azshow-backstage-options = Options
azshow-backstage-about = About
azshow-variant = Variant
azshow-fonts = Fonts
azshow-slide-size = Slide size
azshow-create = Create
azshow-open-sample = Open the sample deck
azshow-no-decks = No presentations yet
azshow-decks-saved-under = Decks are saved under { $folder }
azshow-deck-row = { $count ->
    [one] { $count } slide - { $path }
   *[other] { $count } slides - { $path }
 }
azshow-open = Open
azshow-refresh = Refresh
azshow-sample-deck = Sample deck
azshow-no-deck-open = No presentation is open.
azshow-info-slides = { $count ->
    [one] { $count } slide, { $size }
   *[other] { $count } slides, { $size }
 }
azshow-info-theme = Theme: { $theme } ({ $fonts })
azshow-info-file = File: { $file }
azshow-info-changed = Changed since the last save.
azshow-info-saved = Saved
azshow-close-deck = Close this presentation
azshow-export-pdf-about = Exports all slides to a PDF in show/exports/ (opacity and filter effects are omitted).
azshow-create-pdf = Create PDF
azshow-export-picture-about = Save the current slide as a PNG picture in show/exports/ (open the Slides view first).
azshow-save-picture = Save Slide as Picture
azshow-no-settings = The settings are not available.
azshow-copyright = Copyright 2026 Felix Schuett. MIT license.
azshow-slide-n-title = Slide { $n }: { $title }
azshow-slides = Slides
azshow-slide-of = Slide { $n } of { $count }
azshow-notes-prompt = Speaker notes
azshow-notes = Notes
azshow-size-position = Size & Position
azshow-width = Width
azshow-height = Height
azshow-rotation = Rotation
azshow-fill = Fill
azshow-gradient = Gradient
azshow-status-no-deck = NO PRESENTATION
azshow-monitor-automatic = Automatic
azshow-duration = Duration: { $seconds } s
azshow-order = Order: { $n }
azshow-fit-contain = Fit
azshow-fit-cover = Fill
azshow-fit-stretch = Stretch
azshow-align-left = Align left
azshow-align-right = Align right
azshow-animation = Animation
azshow-apply-all = Apply to All
azshow-arrange = Arrange
azshow-bar = Bar
azshow-bold = Bold
azshow-bring-forward = Bring Forward
azshow-bring-front = Bring to Front
azshow-bullets = Bullets
azshow-center = Center
azshow-charts = Charts
azshow-clipboard = Clipboard
azshow-copy = Copy
azshow-customize = Customize
azshow-cut = Cut
azshow-decrease-font-size = Decrease font size
azshow-decrease-list-level = Decrease list level
azshow-delete = Delete
azshow-duplicate = Duplicate
azshow-editing = Editing
azshow-fill-2 = Fill 2
azshow-fill-theme-colour = Fill with theme color
azshow-find = Find
azshow-fit-window = Fit to Window
azshow-font = Font
azshow-font-color-accent = Font color: accent
azshow-font-color-automatic = Font color: automatic
azshow-from-beginning = From Beginning
azshow-from-current-slide = From Current Slide
azshow-group = Group
azshow-hide-slide = Hide Slide
azshow-illustrations = Illustrations
azshow-images = Images
azshow-increase-font-size = Increase font size
azshow-increase-list-level = Increase list level
azshow-italic = Italic
azshow-justify = Justify
azshow-line = Line
azshow-longer = Longer
azshow-media = Media
azshow-monitors = Monitors
azshow-move-earlier = Move Earlier
azshow-move-later = Move Later
azshow-new-slide = New Slide
azshow-new-slide-full = The deck has the most slides it can hold.
azshow-no-fill = No Fill
azshow-no-outline = No Outline
azshow-options = Options
azshow-outline = Outline
azshow-paragraph = Paragraph
azshow-paste = Paste
azshow-picture = Picture
azshow-pie = Pie
azshow-presentation-views = Presentation Views
azshow-presenter-view = Presenter View on
azshow-preview = Preview
azshow-redo = Redo
azshow-replace = Replace
azshow-reset = Reset
azshow-section = Section
azshow-select-all = Select All
azshow-send-back = Send to Back
azshow-send-backward = Send Backward
azshow-set-up = Set Up
azshow-shape-styles = Shape Styles
azshow-shorter = Shorter
azshow-show = Show
azshow-soft-ground = Soft Ground
azshow-start-slide-show = Start Slide Show
azshow-strikethrough = Strikethrough
azshow-tab-design = DESIGN
azshow-tab-file = FILE
azshow-tab-format = FORMAT
azshow-tab-home = HOME
azshow-tab-insert = INSERT
azshow-table = Table
azshow-tables = Tables
azshow-text-box = Text Box
azshow-theme-ground = Theme Ground
azshow-themes = Themes
azshow-timing = Timing
azshow-transition-slide = Transition to This Slide
azshow-underline = Underline
azshow-undo = Undo
azshow-ungroup = Ungroup
azshow-variants = Variants
azshow-video = Video
azshow-embed = Document
azshow-window = Window
azshow-zoom = Zoom
azshow-zoom-in = Zoom In
azshow-zoom-out = Zoom Out
azshow-apply-to-all = Apply To All

## The window: the sidebar, the rail, the location, the sheet, the notes pane

azshow-sidebar-label = Presentations and slides
azshow-slide-untitled = Untitled slide
azshow-slide-hidden = hidden
azshow-slides-more = { $count ->
    [one] { $count } more slide
   *[other] { $count } more slides
 }
azshow-slides-loading = { $count ->
    [one] Loading { $count } more slide...
   *[other] Loading { $count } more slides...
 }
azshow-read-only-opening = Read only until the whole file is open.
azshow-location-presentations = Presentations
azshow-sheet-show = Show
azshow-sheet-collab-on = Switch collaboration on
azshow-sheet-collab-off = Switch collaboration off
azshow-sheet-export-pdf = Export as PDF
azshow-sheet-export-pptx = Export as PowerPoint
azshow-export-pptx-about = Exports a PowerPoint (.pptx) file with shapes, text, speaker notes, and images (animations and slide masters are omitted).
azshow-export-pptx = Export as PowerPoint
azshow-save-copy-pptx = Save as PowerPoint...
azshow-pptx-failed = Could not create PowerPoint file: { $why }
azshow-sheet-export-deck = Save a copy as .show
azshow-sheet-close = Close
azshow-pane-find = Find and replace
azshow-close-pane = Close the pane
azshow-quick-next-layout = Next layout
azshow-quick-insert = Insert
azshow-quick-text = Change the selected text
azshow-drawing = Drawing
azshow-quick-next-theme = Next theme color
azshow-quick-play = Start the show
azshow-tab-present = PRESENT
azshow-shapes = Shapes
azshow-preview-transition = Transition Preview
azshow-preview-animation = Animation Preview
azshow-animation-order = Order
azshow-thumbnails = Thumbnails
azshow-status-saving = SAVING
azshow-shortcuts-view = View
azshow-shortcut-notes = Show or hide the notes pane

## Limits and files

azshow-notes-too-long = The notes of a slide hold at most { $count } characters.
azshow-title-cut = The title was cut to { $count } characters.
azshow-title-blank = A title cannot be empty: the deck keeps its title.
azshow-too-many-slides = A presentation can contain at most { $count } slides.
azshow-open-file = Open a file...
azshow-importing = Opening { $name }...
azshow-imported = Opened { $name }
azshow-imported-missing = { $count ->
    [one] Opened { $name }: { $count } picture is missing from the file and shows as a placeholder.
   *[other] Opened { $name }: { $count } pictures are missing from the file and show as placeholders.
 }
azshow-import-failed = Could not open the file: { $why }
azshow-slides-cut = This deck exceeds the slide limit: opened the first { $max } slides and skipped { $count }.
azshow-show-files = AzShow, PowerPoint, OpenDocument and Markdown presentations
azshow-export-deck-about = Saves a portable .show bundle including all images in show/exports/.
azshow-save-copy = Save a Copy as .show
azshow-where = Slide { $n } of { $count }
azshow-search-name = Search the slides
azshow-deck-title = Presentation title
azshow-pptx-rewritten = Saving writes a new PowerPoint file from the current deck. Unsupported elements (masters, animations, charts) are omitted.
azshow-section-name = Section name
azshow-section-blank = A section name cannot be empty: the section keeps its name.

## The flow view

azshow-flow-name = Text of the presentation
azshow-flow-title-placeholder = Title
azshow-code = Code
azshow-object = Object
azshow-object-kind = Kind
azshow-object-show = Show on the Slide
azshow-slides-only = Available in the Slides view.
azshow-text-too-long = A text of a slide holds at most { $count } characters.

## Markdown and templates

azshow-export-markdown = Export as Markdown
azshow-export-markdown-about = Exports a folder with deck.md and its pictures to show/exports/ (text sizes, colors and fonts are omitted).
azshow-markdown-overrides = { $count ->
    [one] The size, color or font of { $count } text stays in the deck only.
   *[other] The sizes, colors or fonts of { $count } texts stay in the deck only.
 }
azshow-markdown-pictures = { $count ->
    [one] { $count } picture is missing.
   *[other] { $count } pictures are missing.
 }
azshow-markdown-plain = { $count ->
    [one] { $count } part was read as plain text.
   *[other] { $count } parts were read as plain text.
 }
azshow-markdown-cut = Some parts were too large or not readable and were left out.
azshow-templates = Templates
azshow-templates-own = Added
azshow-templates-app = Built-in
azshow-templates-failed = Could not read the template: { $why }
azshow-template-add = Add a Template...
azshow-template-added = Added { $name }
azshow-template-not-added = Could not add the template: { $why }
azshow-template-export = Save as a File
azshow-template-missing = There is no template named { $name }.
azshow-template-taken = Template: { $name }
azshow-template-use = Use
