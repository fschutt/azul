package main

import (
	azul "azul.rs/ui/go"
)

const (
	spacingStyle = "margin-bottom:10px;"
	contentStyle = "flex-grow:1;overflow:auto;" +
		"padding:20px;background:white;"
	pageStyle = "display:flex;flex-direction:column;" +
		"height:100%;margin:0;padding:0;" +
		"font-family:sans-serif;"
)

type widgetShowcase struct {
	activeTab       uintptr
	progressValue   float32
	checkboxChecked bool
}

func ribbonButton(icon, label string) *azul.RibbonButton {
	return azul.RibbonButtonCreate(
		azul.Str(icon),
		azul.Str(label),
	)
}

func small(icon, label string) azul.RibbonItem {
	button := ribbonButton(icon, label)
	return azul.AzRibbonItem_SmallButton(button.Raw())
}

func menu(icon, label string) azul.RibbonItem {
	button := ribbonButton(icon, label).
		WithArrow(azul.RibbonArrow_Menu)
	return azul.AzRibbonItem_SmallButton(button.Raw())
}

func large(
	icon, label string,
	arrow azul.RibbonArrow,
) azul.RibbonItem {
	button := ribbonButton(icon, label).WithArrow(arrow)
	return azul.AzRibbonItem_LargeButton(button.Raw())
}

func column(items ...azul.RibbonItem) azul.RibbonItem {
	column := azul.RibbonColumnCreate()
	for _, item := range items {
		column.AddItem(item)
	}
	return azul.AzRibbonItem_Column(column.Raw())
}

func row(items ...azul.RibbonItem) azul.RibbonItem {
	row := azul.RibbonRowCreate()
	for _, item := range items {
		row.AddItem(item)
	}
	return azul.AzRibbonItem_Row(row.Raw())
}

func homeTab() *azul.RibbonTab {
	paste := large(
		"content_paste",
		"Paste",
		azul.RibbonArrow_Split,
	)
	clipboard := azul.RibbonGroupCreate(azul.Str("Clipboard")).
		WithItem(paste).
		WithItem(column(
			small("content_cut", "Cut"),
			small("content_copy", "Copy"),
			small("format_paint", "Format Painter"),
		))

	font := azul.RibbonGroupCreate(azul.Str("Font")).
		WithItem(column(
			row(
				small("text_increase", ""),
				small("text_decrease", ""),
				menu("text_fields", ""),
				small("format_clear", ""),
			),
			row(
				small("format_bold", ""),
				small("format_italic", ""),
				small("format_underlined", ""),
				small("strikethrough_s", ""),
				azul.AzRibbonItem_Separator(),
				menu("format_color_text", ""),
			),
		))

	paragraph := azul.RibbonGroupCreate(azul.Str("Paragraph")).
		WithItem(column(
			row(
				menu("format_list_bulleted", ""),
				menu("format_list_numbered", ""),
				azul.AzRibbonItem_Separator(),
				small("format_indent_decrease", ""),
				small("format_indent_increase", ""),
			),
			row(
				small("format_align_left", ""),
				small("format_align_center", ""),
				small("format_align_right", ""),
				azul.AzRibbonItem_Separator(),
				menu("format_line_spacing", ""),
			),
		))

	editing := azul.RibbonGroupCreate(azul.Str("Editing")).
		WithItem(column(
			menu("search", "Find"),
			small("find_replace", "Replace"),
			menu("highlight_alt", "Select"),
		))

	return azul.RibbonTabCreate(azul.Str("HOME")).
		WithGroup(clipboard).
		WithGroup(font).
		WithGroup(paragraph).
		WithGroup(editing)
}

func ribbon(model *widgetShowcase) *azul.Dom {
	tabs := azul.RibbonTabVecFromItem(homeTab())
	file := azul.RibbonAppButtonCreate(azul.Str("FILE"))
	return azul.RibbonCreate(tabs).
		WithAppButton(file).
		WithActiveTab(model.activeTab).
		Dom()
}

func spaced(dom *azul.Dom) *azul.Dom {
	return dom.WithCss(azul.Str(spacingStyle))
}

func layout(
	model *widgetShowcase,
	_ *azul.LayoutCallbackInfo,
) *azul.Dom {
	theme := azul.UiTheme_Flat
	if model.checkboxChecked {
		theme = azul.UiTheme_Flora
	}

	button := azul.ButtonCreate(azul.Str("Click me!")).
		WithTheme(theme)
	button.OnClick(model, azul.Bind(onButtonClick))

	checkbox := azul.CheckBoxCreate(model.checkboxChecked).
		WithTheme(theme)
	checkbox.OnToggle(model, azul.Bind3(onCheckboxToggle))

	progress := azul.ProgressBarCreate(model.progressValue).
		WithTheme(theme)

	textInput := azul.TextInputCreate().
		WithPlaceholder(azul.Str("Enter text here...")).
		WithTheme(theme)

	color := azul.ColorUCreate(100, 150, 200, 255)
	colorInput := azul.ColorInputCreate(color)
	numberInput := azul.NumberInputCreate(42)

	content := azul.DomCreateDiv().
		WithCss(azul.Str(contentStyle)).
		WithChild(spaced(button.Dom())).
		WithChild(spaced(checkbox.Dom())).
		WithChild(spaced(progress.Dom())).
		WithChild(spaced(textInput.Dom())).
		WithChild(spaced(colorInput.Dom())).
		WithChild(spaced(numberInput.Dom()))

	return azul.DomCreateBody().
		WithCss(azul.Str(pageStyle)).
		WithChild(ribbon(model)).
		WithChild(content)
}

func onButtonClick(
	model *widgetShowcase,
	_ *azul.CallbackInfo,
) azul.Update {
	model.progressValue += 10
	if model.progressValue > 100 {
		model.progressValue = 0
	}
	return azul.Update_RefreshDom
}

func onCheckboxToggle(
	model *widgetShowcase,
	_ *azul.CallbackInfo,
	state *azul.CheckBoxState,
) azul.Update {
	model.checkboxChecked = state.Checked()
	return azul.Update_RefreshDom
}

func main() {
	if err := azul.LoadLibrary(""); err != nil {
		panic(err)
	}

	model := &widgetShowcase{progressValue: 25}
	window := azul.WindowCreateOptionsCreate(azul.Bind(layout))
	app := azul.AppCreate(model, azul.AppConfigCreate())
	app.Run(window)
}
