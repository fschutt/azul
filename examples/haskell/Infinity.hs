module Main where

import Azul
import qualified Azul.App as App
import qualified Azul.AppConfig as AppConfig
import qualified Azul.Dom as Dom
import qualified Azul.FullWindowState as FullWindowState
import qualified Azul.LogicalPosition as LogicalPosition
import qualified Azul.LogicalRect as LogicalRect
import qualified Azul.LogicalSize as LogicalSize
import qualified Azul.VirtualViewCallbackInfo
  as VirtualViewCallbackInfo
import qualified Azul.VirtualViewReturn as VirtualViewReturn
import qualified Azul.WindowCreateOptions
  as WindowCreateOptions
import qualified Azul.WindowSize as WindowSize
import Control.Monad (foldM)
import Data.Bits (shiftR, xor)
import Data.Word (Word32)
import Foreign.C.Types (CFloat)
import Text.Printf (printf)

newtype SheetState = SheetState {totalRows :: Int}

totalRowCount, visibleRows :: Int
totalRowCount = 1000000
visibleRows = 48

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

sheetWidth :: CFloat
sheetWidth =
  fromIntegral (rowHeadWidth + length colLabels * colWidth)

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
  ("box-sizing:border-box;"
    ++ "width:%dpx;min-width:%dpx;height:24px;line-height:24px;"
    ++ "border-right:1px solid #9aa2ae;background:#d3d8e0;")
  rowHeadWidth rowHeadWidth

headerCell :: String -> String -> IO Dom
headerCell label title = cell (label ++ "   " ++ title) $ printf
  ("box-sizing:border-box;"
    ++ "width:%dpx;min-width:%dpx;height:24px;line-height:24px;"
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
  ("box-sizing:border-box;"
    ++ "width:%dpx;min-width:%dpx;height:%dpx;line-height:%dpx;"
    ++ "text-align:center;font-size:11px;color:#444444;"
    ++ "background:#eceff4;border-right:1px solid #b6bcc6;"
    ++ "border-bottom:1px solid #d7dbe2;")
  rowHeadWidth rowHeadWidth rowHeight rowHeight

dataCell :: Int -> Int -> IO Dom
dataCell row col = cell (cellText row col) $ printf
  ("box-sizing:border-box;"
    ++ "width:%dpx;min-width:%dpx;height:%dpx;line-height:%dpx;"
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

rect :: CFloat -> CFloat -> CFloat -> CFloat -> IO LogicalRect
rect x y width height = do
  origin <- LogicalPosition.create x y
  extent <- LogicalSize.create width height
  LogicalRect.create origin extent

renderRows
  :: SheetState
  -> VirtualViewCallbackInfo
  -> IO VirtualViewReturn
renderRows s info = do
  scrollY <- VirtualViewCallbackInfo.getScrollOffset info
    >>= LogicalPosition.getY
  let total = totalRows s
      scrolled = floor (max 0 scrollY / fromIntegral rowHeight)
      first = min scrolled (total - 1)
      count = min visibleRows (total - first)
      pixels n = fromIntegral (n * rowHeight)
  container <- mapM sheetRow [first .. first + count - 1]
    >>= \rows -> Dom.createDiv >>= withChildren rows
  visible <- rect 0 (pixels first) sheetWidth (pixels count)
  extent <- rect 0 0 sheetWidth (pixels total)
  VirtualViewReturn.withDom container visible extent

layout :: SheetState -> LayoutCallbackInfo -> IO Dom
layout s _ = do
  title <- cell
    (printf "Sheet1  -  %d rows x %d columns"
      (totalRows s) (length colLabels))
    ("padding:8px 12px;background:#217346;color:white;"
      ++ "font-size:13px;font-weight:bold;")
  header <- columnHeader
  view <- Dom.createVirtualViewWithModel renderRows
    >>= Dom.withCss
      ("display:flex;flex-grow:1;overflow-y:auto;"
        ++ "overflow-x:hidden;background:#ffffff;")
  status <- cell
    ("Ready   -   only the visible band of "
      ++ "cells exists in the DOM")
    ("padding:4px 12px;background:#f1f3f6;"
      ++ "border-top:1px solid #c9ced6;color:#55606e;"
      ++ "font-size:11px;")
  Dom.createBody
    >>= Dom.withCss
      ("display:flex;flex-direction:column;height:100%;"
        ++ "margin:0;padding:0;font-family:sans-serif;"
        ++ "background:#ffffff;")
    >>= withChildren [title, header, view, status]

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
  titled
    "Infinity - 1M row spreadsheet"
    (sheetWidth + 18)
    620
    window
  AppConfig.create
    >>= App.create (SheetState totalRowCount)
    >>= App.run window
