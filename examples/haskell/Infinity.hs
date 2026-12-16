module Main where

import Azul
import qualified Azul.App as App
import qualified Azul.AppConfig as AppConfig
import qualified Azul.CallbackInfo as CallbackInfo
import qualified Azul.Dom as Dom
import qualified Azul.DomId as DomId
import qualified Azul.LogicalPosition as LogicalPosition
import qualified Azul.NodeId as NodeId
import qualified Azul.WindowCreateOptions
  as WindowCreateOptions
import Control.Monad (foldM)
import Data.Bits (shiftR, xor)
import Data.Word (Word32)
import Text.Printf (printf)

data SheetState = SheetState
  { totalRows :: Int
  , firstRow :: Int
  }

type Handler =
  SheetState -> CallbackInfo -> (SheetState, Update)

totalRowCount, visibleRows, page :: Int
totalRowCount = 1000000
visibleRows = 60
page = 25

rowHeight, colWidth, rowHeadWidth :: Int
rowHeight = 22
colWidth = 92
rowHeadWidth = 52

colLabels, colTitles, products, regions :: [String]
colLabels = map pure ['A' .. 'L']
colTitles =
  [ "Order", "Product", "Region", "Qty", "Unit", "Net"
  , "Tax", "Total", "Q1", "Q2", "Q3", "Q4"
  ]
products =
  [ "Widget", "Gasket", "Flange", "Bearing"
  , "Bracket", "Spindle", "Coupler", "Sleeve"
  ]
regions = ["North", "South", "East", "West", "Central"]

scroll, click :: EventFilter
scroll = EventFilter_Hover HoverEventFilter_Scroll
click = EventFilter_Hover HoverEventFilter_MouseUp

hash2 :: Int -> Int -> Word32
hash2 row col = h3 `xor` (h3 `shiftR` 16)
  where
    h0 = fromIntegral ((row * 2654435761) `xor` (col * 40503))
    h1 = h0 `xor` (h0 `shiftR` 13)
    h3 = h1 * 1274126177

cellText :: Int -> Int -> String
cellText row col
  | col == 0 = printf "SO-%06d" (100000 + row)
  | col == 1 = pick products
  | col == 2 = pick regions
  | col == 3 = show (h `mod` 90 + 10)
  | otherwise =
    printf "%d.%02d" (h `mod` 900 + 10) (h `mod` 100)
  where
    h = hash2 row col
    pick xs = xs !! (fromIntegral h `mod` length xs)

withChildren :: [Dom] -> Dom -> IO Dom
withChildren children parent =
  foldM (flip Dom.withChild) parent children

cell :: String -> String -> IO Dom
cell text style = do
  label <- Dom.createPWithText text
  Dom.createDiv >>= Dom.withCss style >>= Dom.withChild label

rowHeadHeader :: IO Dom
rowHeadHeader = cell "" $ printf
  ("width:%dpx;min-width:%dpx;height:24px;line-height:24px;"
    ++ "border-right:1px solid #9aa2ae;background:#d3d8e0;")
  rowHeadWidth rowHeadWidth

headerCell :: String -> String -> IO Dom
headerCell label title = cell (label ++ "   " ++ title) $ printf
  ("width:%dpx;min-width:%dpx;height:24px;line-height:24px;"
    ++ "padding-left:6px;font-size:11px;font-weight:bold;"
    ++ "color:#33404f;overflow:hidden;"
    ++ "border-right:1px solid #9aa2ae;")
  colWidth colWidth

columnHeader :: IO Dom
columnHeader = do
  corner <- rowHeadHeader
  titles <- sequence (zipWith headerCell colLabels colTitles)
  Dom.createDiv
    >>= Dom.withCss
      ("display:flex;flex-direction:row;background:#dfe3ea;"
        ++ "border-bottom:1px solid #9aa2ae;")
    >>= withChildren (corner : titles)

rowNumber :: Int -> IO Dom
rowNumber row = cell (show (row + 1)) $ printf
  ("width:%dpx;min-width:%dpx;height:%dpx;line-height:%dpx;"
    ++ "text-align:center;font-size:11px;color:#444444;"
    ++ "background:#eceff4;border-right:1px solid #b6bcc6;"
    ++ "border-bottom:1px solid #d7dbe2;")
  rowHeadWidth rowHeadWidth rowHeight rowHeight

dataCell :: Int -> Int -> IO Dom
dataCell row col = cell (cellText row col) $ printf
  ("width:%dpx;min-width:%dpx;height:%dpx;line-height:%dpx;"
    ++ "padding-left:6px;padding-right:6px;font-size:12px;"
    ++ "color:#1f2933;text-align:%s;overflow:hidden;"
    ++ "border-right:1px solid #d7dbe2;"
    ++ "border-bottom:1px solid #d7dbe2;")
  colWidth colWidth rowHeight rowHeight align
  where
    align = if col >= 3 then "right" else "left" :: String

sheetRow :: Int -> IO Dom
sheetRow row = do
  number <- rowNumber row
  cells <- mapM (dataCell row) [0 .. length colLabels - 1]
  Dom.createDiv
    >>= Dom.withCss (printf
      ("display:flex;flex-direction:row;height:%dpx;"
        ++ "background:%s;")
      rowHeight band)
    >>= withChildren (number : cells)
  where
    band = if even row then "#ffffff" else "#f6f8fb" :: String

sheetRows :: SheetState -> IO Dom
sheetRows s = do
  rows <- mapM sheetRow [firstRow s .. end - 1]
  Dom.createDiv >>= withChildren rows
  where
    end = min (firstRow s + visibleRows) (totalRows s)

scrollBy :: Int -> SheetState -> (SheetState, Update)
scrollBy rows s
  | next == firstRow s = (s, Update_DoNothing)
  | otherwise = (s { firstRow = next }, Update_RefreshDom)
  where
    limit = totalRows s - visibleRows
    next = max 0 (min limit (firstRow s + rows))

onScroll
  :: SheetState -> CallbackInfo -> IO (SheetState, Update)
onScroll s info = do
  root <- DomId.default'
  node <- NodeId.create 0
  delta <- CallbackInfo.getScrollDelta root node info
  case delta of
    Nothing -> pure (s, Update_DoNothing)
    Just position -> do
      y <- LogicalPosition.getY position
      pure (scrollBy (if y > 0 then -page else page) s)

onPageDown, onPageUp :: Handler
onPageDown s _ = scrollBy page s
onPageUp s _ = scrollBy (-page) s

pagerButton :: String -> Handler -> IO Dom
pagerButton text callback = do
  label <- Dom.createPWithText text
  Dom.createDiv
    >>= Dom.withCss
      ("padding:2px 10px;margin-right:6px;background:#ffffff;"
        ++ "color:#33404f;border:1px solid #b6bcc6;"
        ++ "font-size:11px;cursor:pointer;")
    >>= Dom.withChild label
    >>= Dom.withCallbackWithModel click callback

layout :: SheetState -> LayoutCallbackInfo -> IO Dom
layout s _ = do
  caption <- Dom.createPWithText (printf
    "Sheet1  -  %d rows x %d columns"
    (totalRows s) (length colLabels))
  title <- Dom.createDiv
    >>= Dom.withCss
      ("padding:8px 12px;background:#217346;color:white;"
        ++ "font-size:13px;font-weight:bold;")
    >>= Dom.withChild caption
  header <- columnHeader
  rows <- sheetRows s
  viewport <- Dom.createDiv
    >>= Dom.withCss
      ("flex-grow:1;overflow-y:auto;overflow-x:hidden;"
        ++ "background:#ffffff;")
    >>= Dom.withCallbackWithModel scroll onScroll
    >>= Dom.withChild rows
  prev <- pagerButton "Prev" onPageUp
  next <- pagerButton "Next" onPageDown
  range <- Dom.createPWithText (printf "rows %d - %d of %d"
    (firstRow s + 1) (firstRow s + visibleRows) (totalRows s))
  status <- Dom.createDiv
    >>= Dom.withCss
      ("display:flex;flex-direction:row;align-items:center;"
        ++ "padding:4px 12px;background:#f1f3f6;"
        ++ "border-top:1px solid #c9ced6;color:#55606e;"
        ++ "font-size:11px;")
    >>= withChildren [prev, next, range]
  Dom.createBody
    >>= Dom.withCss
      ("display:flex;flex-direction:column;height:100%;"
        ++ "margin:0;padding:0;font-family:sans-serif;"
        ++ "background:#ffffff;")
    >>= withChildren [title, header, viewport, status]

main :: IO ()
main = do
  window <- WindowCreateOptions.create layout
  AppConfig.create
    >>= App.create (SheetState totalRowCount 0)
    >>= App.run window
