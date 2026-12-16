module Main where

import Azul
import qualified Azul.AccessibilityInfo as AccessibilityInfo
import qualified Azul.App as App
import qualified Azul.AppConfig as AppConfig
import qualified Azul.Dom as Dom
import qualified Azul.FullWindowState as FullWindowState
import qualified Azul.HttpClient as HttpClient
import qualified Azul.HttpClientConfig as HttpClientConfig
import qualified Azul.LogicalSize as LogicalSize
import qualified Azul.MapSetup as MapSetup
import qualified Azul.MapTileLayer as MapTileLayer
import qualified Azul.MapViewport as MapViewport
import qualified Azul.MapWidget as MapWidget
import qualified Azul.ThreadPool as ThreadPool
import qualified Azul.WindowCreateOptions
  as WindowCreateOptions
import qualified Azul.WindowSize as WindowSize
import Control.Monad (foldM)
import Foreign.C.Types (CFloat)
import Text.Printf (printf)

data MapState = MapState
  { viewport :: MapViewport
  , tiles :: HttpClient
  , workers :: ThreadPool
  }

type Handler = MapState -> CallbackInfo -> IO Update

click :: EventFilter
click = EventFilter_Hover HoverEventFilter_MouseUp

titleStyle :: String
titleStyle =
  "font-size: 17px; font-weight: bold; margin-right: 14px;"

zoomButtonStyle :: String
zoomButtonStyle =
  "width: 30px; height: 30px; line-height: 30px; "
    ++ "text-align: center; background: white; "
    ++ "color: #333333; border: 1px solid #b0b0b0; "
    ++ "border-radius: 6px; margin-right: 6px; "
    ++ "font-size: 18px; cursor: pointer;"

newState :: IO MapState
newState = do
  view <- MapViewport.default'
  MapViewport.setCentreLatDeg 48.2082 view
  MapViewport.setCentreLonDeg 16.3738 view
  MapViewport.setZoom 6 view
  MapViewport.setBearingDeg 0 view
  MapViewport.setPitchDeg 0 view
  client <- HttpClientConfig.create >>= HttpClient.create
  pool <- ThreadPool.create 4
  pure (MapState view client pool)

withChildren :: [Dom] -> Dom -> IO Dom
withChildren children parent =
  foldM (flip Dom.withChild) parent children

label :: String -> String -> IO Dom
label text style =
  Dom.createSpanWithText text >>= Dom.withCss style

zoomButton :: String -> String -> Handler -> IO Dom
zoomButton glyph name callback = do
  info <- AccessibilityInfo.named name
    AccessibilityRole_PushButton
  label glyph zoomButtonStyle
    >>= Dom.withCallbackWithModel click callback
    >>= Dom.withAccessibilityInfo info

changeZoom :: CFloat -> Handler
changeZoom delta state _ = do
  zoom <- MapViewport.getZoom (viewport state)
  let clamped = max 1 (min 14 (zoom + delta))
  MapViewport.setZoom clamped (viewport state)
  pure Update_RefreshDom

onZoomIn, onZoomOut :: Handler
onZoomIn = changeZoom 1
onZoomOut = changeZoom (-1)

onMapMount
  :: MapState -> CallbackInfo -> MapSetup -> IO MapSetup
onMapMount state _ setup = do
  client <- HttpClient.clone (tiles state)
  pool <- ThreadPool.clone (workers state)
  MapSetup.withHttpClient client setup
    >>= MapSetup.withThreadPool pool
    >>= MapSetup.withMaxInFlight 8

subtitle :: CFloat -> String
subtitle zoom =
  printf "vector tiles over HTTPS   -   zoom %.0f" shown
  where
    shown = realToFrac zoom :: Double

layout :: MapState -> LayoutCallbackInfo -> IO Dom
layout state _ = do
  layer <- MapTileLayer.default'
  credit <- MapTileLayer.getAttribution layer
  model <- refAnyCreate state
  mapDom <- MapWidget.create layer
    >>= MapWidget.withTheme MapTheme_System
    >>= MapWidget.withViewport (viewport state)
    >>= MapWidget.withOnMount model onMapMount
    >>= MapWidget.dom
    >>= Dom.withCss "width: 100%; height: 100%;"
  zoom <- MapViewport.getZoom (viewport state)
  title <- label "Azul Maps" titleStyle
  detail <- label (subtitle zoom)
    "font-size: 12px; color: #c7d0dc;"
  header <- Dom.createDiv
    >>= Dom.withCss
      ("display: flex; flex-direction: row; "
        ++ "align-items: center; padding: 10px 14px; "
        ++ "background: #2f3b4f; color: white;")
    >>= withChildren [title, detail]
  zoomIn <- zoomButton "+" "Zoom in" onZoomIn
  zoomOut <- zoomButton "-" "Zoom out" onZoomOut
  controls <- Dom.createDiv
    >>= Dom.withCss
      ("position: absolute; left: 12px; top: 12px; "
        ++ "display: flex; flex-direction: row;")
    >>= withChildren [zoomIn, zoomOut]
  frame <- Dom.createDiv
    >>= Dom.withCss
      ("flex-grow: 1; margin: 12px; border-radius: 14px; "
        ++ "overflow: hidden; border: 1px solid #c3cad4; "
        ++ "background: #dfe5ec; position: relative;")
    >>= withChildren [mapDom, controls]
  footer <- label credit
    ("padding: 6px 14px; background: #f7f9fb; "
      ++ "border-top: 1px solid #d3d9e2; color: #55606e; "
      ++ "font-size: 11px;")
  Dom.createBody
    >>= Dom.withCss
      ("display: flex; flex-direction: column; "
        ++ "height: 100%; margin: 0; padding: 0; "
        ++ "background: #eef1f5; font-family: sans-serif;")
    >>= withChildren [header, frame, footer]

titled
  :: String -> CFloat -> CFloat -> WindowCreateOptions -> IO ()
titled title width height window = do
  state <- WindowCreateOptions.getWindowState window
  FullWindowState.setTitle title state
  size <- FullWindowState.getSize state
  dimensions <- LogicalSize.create width height
  WindowSize.setDimensions dimensions size
  FullWindowState.setSize size state
  WindowCreateOptions.setWindowState state window

main :: IO ()
main = do
  window <- WindowCreateOptions.create layout
  titled "Azul Maps" 900 620 window
  state <- newState
  AppConfig.create
    >>= App.create state
    >>= App.run window
