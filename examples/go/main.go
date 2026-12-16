package main

import (
	"fmt"

	azul "azul.rs/ui/go"
)

type counterModel struct {
	Counter int
}

func onClick(
	m *counterModel,
	_ *azul.CallbackInfo,
) azul.Update {
	m.Counter++
	return azul.Update_RefreshDom
}

func layout(
	m *counterModel,
	_ *azul.LayoutCallbackInfo,
) *azul.Dom {
	counter := fmt.Sprintf("%d", m.Counter)
	label := azul.DomCreatePWithText(azul.Str(counter)).
		WithCss(azul.Str("font-size: 32px; margin: 0;"))

	button := azul.ButtonCreate(azul.Str("Increase counter"))
	button.OnClick(m, azul.Bind(onClick))
	buttonDom := button.Dom().WithCss(azul.Str("flex-grow: 1;"))

	return azul.DomCreateBody().
		WithChild(label).
		WithChild(buttonDom)
}

func main() {
	if err := azul.LoadLibrary(""); err != nil {
		panic(err)
	}

	model := &counterModel{Counter: 5}
	window := azul.WindowCreateOptionsCreate(azul.Bind(layout))
	app := azul.AppCreate(model, azul.AppConfigCreate())
	app.Run(window)
}
