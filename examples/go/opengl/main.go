package main

import (
	"fmt"
	"math"

	azul "azul.rs/ui/go"
)

const buttonStyle = "padding:6px 14px;margin-right:8px;" +
	"background:#2d3f5e;color:white;" +
	"border:1px solid #4a6a9e;font-size:12px;cursor:pointer;"

const titleStyle = "color:white;font-size:22px;" +
	"margin-bottom:16px;"

const quadStyle = "width:160px;height:160px;" +
	"background:#39c0ed;border-radius:12px;" +
	"box-shadow:0px 0px 24px rgba(0,0,0,0.6);" +
	"transform:rotate(%.0fdeg);"

const stageStyle = "flex-grow:1;min-height:280px;" +
	"border-radius:10px;background:#222222;" +
	"display:flex;align-items:center;justify-content:center;" +
	"margin-bottom:16px;"

const controlsStyle = "display:flex;flex-direction:row;" +
	"align-items:center;"

const statusStyle = "color:#9fb0c4;font-size:12px;"

const pageStyle = "display:flex;flex-direction:column;" +
	"height:100%;padding:20px;background:#16213e;" +
	"font-family:sans-serif;"

var click = azul.AzEventFilter_Hover(
	azul.HoverEventFilter_MouseUp,
)

type openGlState struct {
	rotationDeg float64
	stepDeg     float64
}

func paragraph(text string) *azul.Dom {
	return azul.DomCreatePWithText(azul.Str(text))
}

func button(
	text string,
	state *openGlState,
	callback func(any, *azul.CallbackInfo) any,
) *azul.Dom {
	return azul.DomCreateDiv().
		WithCss(azul.Str(buttonStyle)).
		WithChild(paragraph(text)).
		WithCallback(click, state, callback)
}

func onRotate(
	state *openGlState,
	_ *azul.CallbackInfo,
) azul.Update {
	next := state.rotationDeg + state.stepDeg
	state.rotationDeg = math.Mod(next, 360)
	return azul.Update_RefreshDom
}

func onFaster(
	state *openGlState,
	_ *azul.CallbackInfo,
) azul.Update {
	state.stepDeg = min(90, state.stepDeg+5)
	return azul.Update_RefreshDom
}

func onSlower(
	state *openGlState,
	_ *azul.CallbackInfo,
) azul.Update {
	state.stepDeg = max(5, state.stepDeg-5)
	return azul.Update_RefreshDom
}

func layout(
	state *openGlState,
	_ *azul.LayoutCallbackInfo,
) *azul.Dom {
	title := azul.DomCreateDiv().
		WithCss(azul.Str(titleStyle)).
		WithChild(paragraph("OpenGL Integration Demo"))

	quad := azul.DomCreateDiv().WithCss(azul.Str(
		fmt.Sprintf(quadStyle, state.rotationDeg),
	))

	stage := azul.DomCreateDiv().
		WithCss(azul.Str(stageStyle)).
		WithChild(quad)

	status := fmt.Sprintf(
		"%.0f deg   step %.0f deg",
		state.rotationDeg,
		state.stepDeg,
	)
	controls := azul.DomCreateDiv().
		WithCss(azul.Str(controlsStyle)).
		WithChild(button("Rotate", state, azul.Bind(onRotate))).
		WithChild(button("Faster", state, azul.Bind(onFaster))).
		WithChild(button("Slower", state, azul.Bind(onSlower))).
		WithChild(azul.DomCreateDiv().
			WithCss(azul.Str(statusStyle)).
			WithChild(paragraph(status)))

	return azul.DomCreateBody().
		WithCss(azul.Str(pageStyle)).
		WithChild(title).
		WithChild(stage).
		WithChild(controls)
}

func main() {
	if err := azul.LoadLibrary(""); err != nil {
		panic(err)
	}

	state := &openGlState{stepDeg: 15}
	window := azul.WindowCreateOptionsCreate(azul.Bind(layout))
	app := azul.AppCreate(state, azul.AppConfigCreate())
	app.Run(window)
}
