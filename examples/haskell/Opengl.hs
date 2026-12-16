module Main where

import Azul
import qualified Azul.App as App
import qualified Azul.AppConfig as AppConfig
import qualified Azul.Dom as Dom
import qualified Azul.WindowCreateOptions
  as WindowCreateOptions
import Control.Monad (foldM)
import Data.Fixed (mod')
import Text.Printf (printf)

data OpenGlState = OpenGlState
  { rotationDeg :: Double
  , stepDeg :: Double
  }

type Handler =
  OpenGlState -> CallbackInfo -> (OpenGlState, Update)

click :: EventFilter
click = EventFilter_Hover HoverEventFilter_MouseUp

onRotate :: Handler
onRotate s _ = (s { rotationDeg = next }, Update_RefreshDom)
  where
    next = (rotationDeg s + stepDeg s) `mod'` 360

onFaster :: Handler
onFaster s _ =
  (s { stepDeg = min 90 (stepDeg s + 5) }, Update_RefreshDom)

onSlower :: Handler
onSlower s _ =
  (s { stepDeg = max 5 (stepDeg s - 5) }, Update_RefreshDom)

withChildren :: [Dom] -> Dom -> IO Dom
withChildren children parent =
  foldM (flip Dom.withChild) parent children

paragraph :: String -> IO Dom
paragraph text = do
  label <- Dom.createPWithText text
  Dom.createDiv >>= Dom.withChild label

button :: String -> Handler -> IO Dom
button text callback = do
  label <- Dom.createPWithText text
  Dom.createDiv
    >>= Dom.withCss
      ("padding:6px 14px;margin-right:8px;background:#2d3f5e;"
        ++ "color:white;border:1px solid #4a6a9e;"
        ++ "font-size:12px;cursor:pointer;")
    >>= Dom.withChild label
    >>= Dom.withCallbackWithModel click callback

layout :: OpenGlState -> LayoutCallbackInfo -> IO Dom
layout s _ = do
  title <- paragraph "OpenGL Integration Demo"
    >>= Dom.withCss
      "color:white;font-size:22px;margin-bottom:16px;"
  quad <- Dom.createDiv
    >>= Dom.withCss
      (printf ("width:160px;height:160px;background:#39c0ed;"
        ++ "border-radius:12px;"
        ++ "box-shadow:0px 0px 24px rgba(0,0,0,0.6);"
        ++ "transform:rotate(%.0fdeg);") (rotationDeg s))
  stage <- Dom.createDiv
    >>= Dom.withCss
      ("flex-grow:1;min-height:280px;border-radius:10px;"
        ++ "background:#222222;display:flex;align-items:center;"
        ++ "justify-content:center;margin-bottom:16px;")
    >>= Dom.withChild quad
  readout <- paragraph (printf "%.0f deg   step %.0f deg"
    (rotationDeg s) (stepDeg s))
    >>= Dom.withCss "color:#9fb0c4;font-size:12px;"
  controls <- sequence
    [ button "Rotate" onRotate
    , button "Faster" onFaster
    , button "Slower" onSlower
    , pure readout
    ]
  row <- Dom.createDiv
    >>= Dom.withCss
      "display:flex;flex-direction:row;align-items:center;"
    >>= withChildren controls
  Dom.createBody
    >>= Dom.withCss
      ("display:flex;flex-direction:column;height:100%;"
        ++ "padding:20px;background:#16213e;"
        ++ "font-family:sans-serif;")
    >>= withChildren [title, stage, row]

main :: IO ()
main = do
  window <- WindowCreateOptions.create layout
  AppConfig.create
    >>= App.create (OpenGlState 0 15)
    >>= App.run window
