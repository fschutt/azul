package main

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"runtime"

	azul "azul.rs/ui/go"
)

const (
	bodyStyle = "background:linear-gradient(blue,black);" +
		"padding:10px;"
	imageStyle = "flex-grow:1;border-radius:50px;" +
		"box-sizing:border-box;" +
		"box-shadow:0px 0px 10px black;"
	buttonStyle = "margin-top:50px;margin-left:50px;"
)

type dataset struct {
	Coordinates [][][][2]float32 `json:"coordinates"`
}

type openGlState struct {
	rotationDeg    float32
	fillToUpload   *azul.TessellatedSvgNode
	strokeToUpload *azul.TessellatedSvgNode
	fillBuffer     *azul.TessellatedGPUSvgNode
	strokeBuffer   *azul.TessellatedGPUSvgNode
}

func dataPath() string {
	_, file, _, _ := runtime.Caller(0)
	dir := filepath.Dir(file)
	return filepath.Join(dir, "../../assets/testdata.json")
}

func scale(value, origin float32) float32 {
	return ((value-origin)*50000 + 700) * 2
}

func project(point [2]float32) azul.AzSvgPoint {
	return azul.AzSvgPoint{
		X: scale(point[0], 13.804483),
		Y: scale(point[1], 51.05274),
	}
}

func ringPath(ring [][2]float32) *azul.SvgPath {
	var lines []azul.AzSvgPathElement
	for i := 1; i < len(ring); i++ {
		line := azul.AzSvgLine{
			Start: project(ring[i-1]),
			End:   project(ring[i]),
		}
		lines = append(lines, azul.AzSvgPathElement_Line(line))
	}
	return azul.SvgPathCreate(
		azul.SvgPathElementVecFromList(lines),
	)
}

func parseMultipolygons(text []byte) []*azul.SvgMultiPolygon {
	var parsed []dataset
	if err := json.Unmarshal(text, &parsed); err != nil {
		fmt.Fprintln(os.Stderr, "Error parsing JSON:", err)
		return nil
	}

	var polygons []*azul.SvgMultiPolygon
	for _, entry := range parsed {
		if len(entry.Coordinates) == 0 {
			continue
		}
		var rings []*azul.SvgPath
		for _, ring := range entry.Coordinates[0] {
			rings = append(rings, ringPath(ring))
		}
		paths := azul.SvgPathVecFromList(rings)
		polygon := azul.SvgMultiPolygonCreate(paths)
		polygons = append(polygons, polygon)
	}
	return polygons
}

func tessellateFill(
	polygons []*azul.SvgMultiPolygon,
) *azul.TessellatedSvgNode {
	var nodes []*azul.TessellatedSvgNode
	for _, polygon := range polygons {
		style := azul.SvgFillStyleCreateDefault()
		nodes = append(nodes, polygon.TessellateFill(style))
	}
	return azul.TessellatedSvgNodeFromNodes(nodes)
}

func tessellateStroke(
	polygons []*azul.SvgMultiPolygon,
) *azul.TessellatedSvgNode {
	style := azul.SvgStrokeStyleCreateDefault()
	style.SetLineWidth(4)

	var nodes []*azul.TessellatedSvgNode
	for _, polygon := range polygons {
		nodes = append(nodes, polygon.TessellateStroke(style))
	}
	return azul.TessellatedSvgNodeFromNodes(nodes)
}

func color(hex string) *azul.ColorU {
	return azul.ColorUFromStr(azul.Str(hex))
}

func transforms(
	items ...azul.AzStyleTransform,
) *azul.StyleTransformVec {
	return azul.StyleTransformVecFromList(items)
}

func rotate(degrees float32) azul.AzStyleTransform {
	angle := azul.AngleValueDeg(degrees)
	return azul.AzStyleTransform_Rotate(angle.Raw())
}

func centerOnTexture() azul.AzStyleTransform {
	return azul.AzStyleTransform_Translate(
		azul.AzStyleTransformTranslate2D{
			X: azul.PixelValuePercent(50).Raw(),
			Y: azul.PixelValuePercent(50).Raw(),
		},
	)
}

func renderTexture(
	state *openGlState,
	info *azul.RenderImageCallbackInfo,
) *azul.ImageRef {
	size := info.GetBounds().GetPhysicalSize()
	gl, ok := info.GetGlContext()
	fill, stroke := state.fillBuffer, state.strokeBuffer
	if !ok || fill == nil || stroke == nil {
		return azul.ImageRefNullImage(
			uintptr(size.Width),
			uintptr(size.Height),
			azul.RawImageFormat_R8,
			[]byte{},
		)
	}

	background := color("#ffffffef")
	texture := azul.TextureAllocateRgba8(gl, size, background)
	texture.Clear()
	turn := rotate(state.rotationDeg)
	texture.DrawTesselatedSvgGpuNode(
		fill.Clone(),
		size,
		color("#cc00cc"),
		transforms(centerOnTexture(), turn),
	)
	texture.DrawTesselatedSvgGpuNode(
		stroke.Clone(),
		size,
		color("#158DE3"),
		transforms(turn),
	)
	texture.ApplyFxaa()
	return azul.ImageRefGlTexture(texture)
}

func animate(
	state *openGlState,
	_ *azul.TimerCallbackInfo,
) *azul.TimerCallbackReturn {
	state.rotationDeg += 1
	return azul.TimerCallbackReturnContinueAndRefreshDom()
}

func startupWindow(
	state *openGlState,
	info *azul.CallbackInfo,
) azul.Update {
	fill, stroke := state.fillToUpload, state.strokeToUpload
	state.fillToUpload, state.strokeToUpload = nil, nil
	gl, ok := info.GetGlContext()
	if !ok || fill == nil || stroke == nil {
		return azul.Update_DoNothing
	}

	state.fillBuffer = azul.TessellatedGPUSvgNodeCreate(
		fill,
		gl.Clone(),
	)
	state.strokeBuffer = azul.TessellatedGPUSvgNodeCreate(
		stroke,
		gl,
	)

	timer := azul.TimerCreate(
		state,
		azul.Bind(animate),
		info.GetSystemTimeFn(),
	)
	info.AddTimer(azul.TimerIdUnique(), timer)
	return azul.Update_DoNothing
}

func layout(
	state *openGlState,
	_ *azul.LayoutCallbackInfo,
) *azul.Dom {
	button := azul.ButtonCreate(
		azul.Str("Button drawn on top of OpenGL!"),
	).Dom().WithCss(azul.Str(buttonStyle))

	render := azul.Bind(renderTexture)
	texture := azul.ImageRefCallback(render, state)
	image := azul.DomCreateImage(texture).
		WithCss(azul.Str(imageStyle)).
		WithChild(button)

	return azul.DomCreateBody().
		WithCss(azul.Str(bodyStyle)).
		WithChild(image)
}

func main() {
	if err := azul.LoadLibrary(""); err != nil {
		panic(err)
	}

	text, err := os.ReadFile(dataPath())
	if err != nil {
		panic(err)
	}
	polygons := parseMultipolygons(text)
	fmt.Printf("parsed %d multipolygons!\n", len(polygons))

	state := &openGlState{
		fillToUpload:   tessellateFill(polygons),
		strokeToUpload: tessellateStroke(polygons),
	}

	window := azul.WindowCreateOptionsCreate(azul.Bind(layout))
	window.SetCreateCallback(azul.Bind(startupWindow))
	windowState := window.WindowState()
	flags := windowState.Flags()
	flags.Frame = azul.WindowFrame_Maximized
	windowState.SetFlags(flags)

	app := azul.AppCreate(state, azul.AppConfigCreate())
	app.Run(window)
}
