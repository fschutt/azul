module Main where

import Azul
import qualified Azul.AngleValue as AngleValue
import qualified Azul.App as App
import qualified Azul.AppConfig as AppConfig
import qualified Azul.Button as Button
import qualified Azul.CallbackInfo as CallbackInfo
import qualified Azul.ColorU as ColorU
import qualified Azul.Dom as Dom
import qualified Azul.FullWindowState as FullWindowState
import qualified Azul.GlContextPtr as GlContextPtr
import qualified Azul.HidpiAdjustedBounds
  as HidpiAdjustedBounds
import qualified Azul.ImageRef as ImageRef
import qualified Azul.Json as Json
import qualified Azul.JsonParseError as JsonParseError
import qualified Azul.PixelValue as PixelValue
import qualified Azul.RenderImageCallback
  as RenderImageCallback
import qualified Azul.RenderImageCallbackInfo
  as RenderImageCallbackInfo
import qualified Azul.StyleTransform as StyleTransform
import qualified Azul.StyleTransformVec
  as StyleTransformVec
import qualified Azul.SvgFillStyle as SvgFillStyle
import qualified Azul.SvgMultiPolygon as SvgMultiPolygon
import qualified Azul.SvgPath as SvgPath
import qualified Azul.SvgPathElementVec
  as SvgPathElementVec
import qualified Azul.SvgPathVec as SvgPathVec
import qualified Azul.SvgStrokeStyle as SvgStrokeStyle
import qualified Azul.TessellatedGPUSvgNode
  as TessellatedGPUSvgNode
import qualified Azul.TessellatedSvgNode
  as TessellatedSvgNode
import qualified Azul.Texture as Texture
import qualified Azul.Timer as Timer
import qualified Azul.TimerCallbackReturn
  as TimerCallbackReturn
import qualified Azul.TimerId as TimerId
import qualified Azul.Types.Svg as T
import qualified Azul.WindowCreateOptions
  as WindowCreateOptions
import qualified Azul.WindowFlags as WindowFlags
import Control.Monad (void)
import Data.IORef
import Data.Maybe (catMaybes)
import Foreign.C.Types (CFloat, CSize)
import System.IO (hPutStrLn, stderr)

type Meshes = (TessellatedSvgNode, TessellatedSvgNode)

type Buffers = (TessellatedGPUSvgNode, TessellatedGPUSvgNode)

data OpenGlState = OpenGlState
  { rotation :: IORef CFloat
  , pending :: IORef (Maybe Meshes)
  , uploaded :: IORef (Maybe Buffers)
  }

dataPath :: FilePath
dataPath = "../assets/testdata.json"

bodyStyle, imageStyle, buttonStyle :: String
bodyStyle =
  "background:linear-gradient(blue,black);padding:10px;"
imageStyle =
  "flex-grow:1;border-radius:50px;box-sizing:border-box;"
    ++ "box-shadow:0px 0px 10px black;"
buttonStyle = "margin-top:50px;margin-left:50px;"

project :: CFloat -> CFloat -> CFloat
project origin value = ((value - origin) * 50000 + 700) * 2

elements :: Json -> IO [Json]
elements array = do
  count <- Json.len array
  let indices = take (fromIntegral count) [0 ..]
  catMaybes <$> mapM (`Json.getIndex` array) indices

coordinate :: CSize -> Json -> IO (Maybe CFloat)
coordinate index pair = do
  item <- Json.getIndex index pair
  value <- maybe (pure Nothing) Json.asFloat item
  pure (realToFrac <$> value)

pointOf :: Json -> IO (Maybe T.SvgPoint)
pointOf pair = do
  x <- coordinate 0 pair
  y <- coordinate 1 pair
  pure (T.SvgPoint <$> fmap (project 13.804483) x
    <*> fmap (project 51.05274) y)

ringPath :: Json -> IO SvgPath
ringPath ring = do
  points <- catMaybes <$> (elements ring >>= mapM pointOf)
  let segments = zipWith SvgLine points (drop 1 points)
  SvgPathElementVec.fromList
      (map SvgPathElement_Line segments)
    >>= SvgPath.create

multiPolygon :: Json -> IO (Maybe SvgMultiPolygon)
multiPolygon dataset = do
  coordinates <- Json.getKey "coordinates" dataset
  rings <- maybe (pure Nothing) (Json.getIndex 0) coordinates
  traverse polygonOf rings

polygonOf :: Json -> IO SvgMultiPolygon
polygonOf rings =
  elements rings
    >>= mapM ringPath
    >>= SvgPathVec.fromList
    >>= SvgMultiPolygon.create

parseMultipolygons :: String -> IO [SvgMultiPolygon]
parseMultipolygons text = do
  parsed <- Json.parse text
  case parsed of
    Left err -> do
      message <- JsonParseError.getMessage err
      hPutStrLn stderr ("Error parsing JSON: " ++ message)
      pure []
    Right json ->
      catMaybes <$> (elements json >>= mapM multiPolygon)

fill :: SvgMultiPolygon -> IO TessellatedSvgNode
fill polygon =
  SvgFillStyle.default'
    >>= \style -> SvgMultiPolygon.tessellateFill style polygon

stroke :: SvgMultiPolygon -> IO TessellatedSvgNode
stroke polygon =
  SvgStrokeStyle.default'
    >>= SvgStrokeStyle.withLineWidth 4
    >>= \style -> SvgMultiPolygon.tessellateStroke style polygon

rotate :: CFloat -> IO StyleTransform
rotate degrees =
  AngleValue.deg degrees >>= StyleTransform.rotate

centered :: IO StyleTransform
centered = do
  half <- PixelValue.percent 50 >>= pixelValueToValue
  StyleTransform.translate (StyleTransformTranslate2D half half)

paint
  :: Texture
  -> PhysicalSizeU32
  -> TessellatedGPUSvgNode
  -> String
  -> [StyleTransform]
  -> IO ()
paint texture size mesh color transforms = do
  copy <- TessellatedGPUSvgNode.clone mesh
  tint <- ColorU.fromStr color
  vec <- StyleTransformVec.fromList transforms
  void $ Texture.drawTesselatedSvgGpuNode
    copy size tint vec texture

draw
  :: GlContextPtr
  -> PhysicalSizeU32
  -> CFloat
  -> Buffers
  -> IO ImageRef
draw gl size degrees (fillMesh, strokeMesh) = do
  texture <- ColorU.fromStr "#ffffffef"
    >>= Texture.allocateRgba8 gl size
  Texture.clear texture
  spin <- rotate degrees
  middle <- centered
  paint texture size fillMesh "#cc00cc" [middle, spin]
  paint texture size strokeMesh "#158DE3" [spin]
  void (Texture.applyFxaa texture)
  ImageRef.glTexture texture

blank :: PhysicalSizeU32 -> IO ImageRef
blank size =
  ImageRef.nullImage
    (fromIntegral (physicalSizeU32Width size))
    (fromIntegral (physicalSizeU32Height size))
    RawImageFormat_R8
    []

renderTexture
  :: OpenGlState -> RenderImageCallbackInfo -> IO ImageRef
renderTexture state info = do
  size <- RenderImageCallbackInfo.getBounds info
    >>= HidpiAdjustedBounds.getPhysicalSize
  context <- RenderImageCallbackInfo.getGlContext info
  buffers <- readIORef (uploaded state)
  degrees <- readIORef (rotation state)
  case (context, buffers) of
    (Just gl, Just pair) -> draw gl size degrees pair
    _ -> blank size

upload :: OpenGlState -> GlContextPtr -> Meshes -> IO ()
upload state context (fillNode, strokeNode) = do
  spare <- GlContextPtr.clone context
  fillMesh <- TessellatedGPUSvgNode.create fillNode spare
  strokeMesh <- TessellatedGPUSvgNode.create strokeNode context
  writeIORef (uploaded state) (Just (fillMesh, strokeMesh))

animate
  :: OpenGlState -> TimerCallbackInfo -> IO TimerCallbackReturn
animate state _ = do
  modifyIORef' (rotation state) (+ 1)
  TimerCallbackReturn.continueAndRefreshDom

startTimer :: CallbackInfo -> IO ()
startTimer info = do
  clock <- CallbackInfo.getSystemTimeFn info
  timer <- Timer.createWithModel animate clock
  timerId <- TimerId.unique
  CallbackInfo.addTimer timerId timer info

startup :: OpenGlState -> CallbackInfo -> IO Update
startup state info = do
  meshes <- atomicModifyIORef' (pending state) ((,) Nothing)
  context <- CallbackInfo.getGlContext info
  case (meshes, context) of
    (Just pair, Just gl) -> do
      upload state gl pair
      startTimer info
    _ -> pure ()
  pure Update_DoNothing

layout :: OpenGlState -> LayoutCallbackInfo -> IO Dom
layout state _ = do
  callback <- RenderImageCallback.toCore renderTexture
  texture <- ImageRef.callback callback state
  caption <- Button.create "Button drawn on top of OpenGL!"
    >>= Button.dom
    >>= Dom.withCss buttonStyle
  image <- Dom.createImage texture
    >>= Dom.withCss imageStyle
    >>= Dom.withChild caption
  Dom.createBody
    >>= Dom.withCss bodyStyle
    >>= Dom.withChild image

maximize :: WindowCreateOptions -> IO ()
maximize window = do
  windowState <- WindowCreateOptions.getWindowState window
  flags <- FullWindowState.getFlags windowState
  WindowFlags.setFrame WindowFrame_Maximized flags
  FullWindowState.setFlags flags windowState
  WindowCreateOptions.setWindowState windowState window

parsedLine :: Int -> String
parsedLine count =
  "parsed " ++ show count ++ " multipolygons!"

joined
  :: (SvgMultiPolygon -> IO TessellatedSvgNode)
  -> [SvgMultiPolygon]
  -> IO TessellatedSvgNode
joined tessellate polygons =
  mapM tessellate polygons >>= TessellatedSvgNode.fromNodes

main :: IO ()
main = do
  polygons <- readFile dataPath >>= parseMultipolygons
  putStrLn (parsedLine (length polygons))
  fillNode <- joined fill polygons
  strokeNode <- joined stroke polygons
  state <- OpenGlState
    <$> newIORef 0
    <*> newIORef (Just (fillNode, strokeNode))
    <*> newIORef Nothing
  window <- WindowCreateOptions.create layout
  WindowCreateOptions.setCreateCallback startup window
  maximize window
  AppConfig.create
    >>= App.create state
    >>= App.run window
