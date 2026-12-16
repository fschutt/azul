package main

import (
	"fmt"

	azul "azul.rs/ui/go"
)

const zoomButtonStyle = "width: 30px; height: 30px; " +
	"line-height: 30px; text-align: center; " +
	"background: white; color: #333333; " +
	"border: 1px solid #b0b0b0; border-radius: 6px; " +
	"margin-right: 6px; font-size: 18px; cursor: pointer;"

const headerStyle = "display: flex; flex-direction: row; " +
	"align-items: center; padding: 10px 14px; " +
	"background: #2f3b4f; color: white;"

const headingStyle = "font-size: 17px; font-weight: bold; " +
	"margin-right: 14px;"

const subtitleStyle = "font-size: 12px; color: #c7d0dc;"

const controlsStyle = "position: absolute; left: 12px; " +
	"top: 12px; display: flex; flex-direction: row;"

const frameStyle = "flex-grow: 1; margin: 12px; " +
	"border-radius: 14px; overflow: hidden; " +
	"border: 1px solid #c3cad4; background: #dfe5ec; " +
	"position: relative;"

const footerStyle = "padding: 6px 14px; background: #f7f9fb; " +
	"border-top: 1px solid #d3d9e2; " +
	"color: #55606e; font-size: 11px;"

const pageStyle = "display: flex; flex-direction: column; " +
	"height: 100%; margin: 0; padding: 0; " +
	"background: #eef1f5; font-family: sans-serif;"

var mouseUp = azul.AzEventFilter_Hover(
	azul.HoverEventFilter_MouseUp,
)

type mapState struct {
	viewport *azul.MapViewport
	tiles    *azul.HttpClient
	workers  *azul.ThreadPool
}

func newMapState() *mapState {
	viewport := azul.MapViewportCreateDefault()
	viewport.SetCentreLatDeg(48.2082)
	viewport.SetCentreLonDeg(16.3738)
	viewport.SetZoom(6)
	viewport.SetBearingDeg(0)
	viewport.SetPitchDeg(0)
	config := azul.HttpClientConfigCreate()
	return &mapState{
		viewport: viewport,
		tiles:    azul.HttpClientCreate(config),
		workers:  azul.ThreadPoolCreate(4),
	}
}

func label(text, css string) *azul.Dom {
	return azul.DomCreateSpanWithText(azul.Str(text)).
		WithCss(azul.Str(css))
}

func zoomButton(
	glyph, name string,
	state *mapState,
	callback func(any, *azul.CallbackInfo) any,
) *azul.Dom {
	info := azul.AccessibilityInfoNamed(
		azul.Str(name),
		azul.AccessibilityRole_PushButton,
	)
	return label(glyph, zoomButtonStyle).
		WithCallback(mouseUp, state, callback).
		WithAccessibilityInfo(info)
}

func changeZoom(state *mapState, delta float32) azul.Update {
	zoom := state.viewport.Zoom() + delta
	state.viewport.SetZoom(max(1, min(14, zoom)))
	return azul.Update_RefreshDom
}

func onZoomIn(
	state *mapState,
	_ *azul.CallbackInfo,
) azul.Update {
	return changeZoom(state, 1)
}

func onZoomOut(
	state *mapState,
	_ *azul.CallbackInfo,
) azul.Update {
	return changeZoom(state, -1)
}

func onMapMount(
	state *mapState,
	_ *azul.CallbackInfo,
	setup *azul.MapSetup,
) *azul.MapSetup {
	return setup.
		WithHttpClient(state.tiles.Clone()).
		WithThreadPool(state.workers.Clone()).
		WithMaxInFlight(8)
}

func layout(
	state *mapState,
	_ *azul.LayoutCallbackInfo,
) *azul.Dom {
	layer := azul.MapTileLayerCreateDefault()
	credit := layer.Attribution()

	mapDom := azul.MapWidgetCreate(layer).
		WithTheme(azul.MapTheme_System).
		WithViewport(state.viewport).
		WithOnMount(state, azul.Bind3(onMapMount)).
		Dom().
		WithCss(azul.Str("width: 100%; height: 100%;"))

	subtitle := fmt.Sprintf(
		"vector tiles over HTTPS   -   zoom %.0f",
		state.viewport.Zoom(),
	)
	header := azul.DomCreateDiv().
		WithCss(azul.Str(headerStyle)).
		WithChild(label("Azul Maps", headingStyle)).
		WithChild(label(subtitle, subtitleStyle))

	zoomIn := azul.Bind(onZoomIn)
	zoomOut := azul.Bind(onZoomOut)
	controls := azul.DomCreateDiv().
		WithCss(azul.Str(controlsStyle)).
		WithChild(zoomButton("+", "Zoom in", state, zoomIn)).
		WithChild(zoomButton("-", "Zoom out", state, zoomOut))

	frame := azul.DomCreateDiv().
		WithCss(azul.Str(frameStyle)).
		WithChild(mapDom).
		WithChild(controls)

	return azul.DomCreateBody().
		WithCss(azul.Str(pageStyle)).
		WithChild(header).
		WithChild(frame).
		WithChild(label(credit, footerStyle))
}

func main() {
	if err := azul.LoadLibrary(""); err != nil {
		panic(err)
	}

	window := azul.WindowCreateOptionsCreate(azul.Bind(layout))
	windowState := window.WindowState()
	windowState.SetTitle("Azul Maps")
	size := windowState.Size()
	size.Dimensions.Width = 900
	size.Dimensions.Height = 620
	windowState.SetSize(size)

	app := azul.AppCreate(newMapState(), azul.AppConfigCreate())
	app.Run(window)
}
