module Main where

import Azul
import qualified Azul.App as App
import qualified Azul.AppConfig as AppConfig
import qualified Azul.Button as Button
import qualified Azul.CheckBox as CheckBox
import qualified Azul.CheckBoxState as CheckBoxState
import qualified Azul.ColorInput as ColorInput
import qualified Azul.ColorU as ColorU
import qualified Azul.Dom as Dom
import qualified Azul.NumberInput as NumberInput
import qualified Azul.ProgressBar as ProgressBar
import qualified Azul.Ribbon as Ribbon
import qualified Azul.RibbonAppButton as RibbonAppButton
import qualified Azul.RibbonButton as RibbonButton
import qualified Azul.RibbonColumn as RibbonColumn
import qualified Azul.RibbonGroup as RibbonGroup
import qualified Azul.RibbonItem as RibbonItem
import qualified Azul.RibbonRow as RibbonRow
import qualified Azul.RibbonTab as RibbonTab
import qualified Azul.RibbonTabVec as RibbonTabVec
import qualified Azul.TextInput as TextInput
import qualified Azul.WindowCreateOptions
  as WindowCreateOptions
import Control.Monad (foldM)

data WidgetShowcase = WidgetShowcase
  { activeTab :: Int
  , progress :: Float
  , checkboxChecked :: Bool
  }

small, menu :: String -> String -> IO RibbonItem
small icon label =
  RibbonButton.create icon label >>= RibbonItem.smallButton
menu icon label =
  RibbonButton.create icon label
    >>= RibbonButton.withArrow RibbonArrow_Menu
    >>= RibbonItem.smallButton

large :: String -> String -> RibbonArrow -> IO RibbonItem
large icon label arrow =
  RibbonButton.create icon label
    >>= RibbonButton.withArrow arrow
    >>= RibbonItem.largeButton

stack
  :: (RibbonItem -> a -> IO a) -> [IO RibbonItem] -> a -> IO a
stack add items container = do
  built <- sequence items
  foldM (flip add) container built

column, row :: [IO RibbonItem] -> IO RibbonItem
column items =
  RibbonColumn.create
    >>= stack RibbonColumn.withItem items
    >>= RibbonItem.column
row items =
  RibbonRow.create
    >>= stack RibbonRow.withItem items
    >>= RibbonItem.row

group :: String -> [IO RibbonItem] -> IO RibbonGroup
group name items =
  RibbonGroup.create name >>= stack RibbonGroup.withItem items

homeTab :: IO RibbonTab
homeTab = do
  clipboard <- group "Clipboard"
    [ large "content_paste" "Paste" RibbonArrow_Split
    , column
      [ small "content_cut" "Cut"
      , small "content_copy" "Copy"
      , small "format_paint" "Format Painter"
      ]
    ]
  font <- group "Font"
    [ column
      [ row
        [ small "text_increase" ""
        , small "text_decrease" ""
        , menu "text_fields" ""
        , small "format_clear" ""
        ]
      , row
        [ small "format_bold" ""
        , small "format_italic" ""
        , small "format_underlined" ""
        , small "strikethrough_s" ""
        , RibbonItem.separator
        , menu "format_color_text" ""
        ]
      ]
    ]
  paragraph <- group "Paragraph"
    [ column
      [ row
        [ menu "format_list_bulleted" ""
        , menu "format_list_numbered" ""
        , RibbonItem.separator
        , small "format_indent_decrease" ""
        , small "format_indent_increase" ""
        ]
      , row
        [ small "format_align_left" ""
        , small "format_align_center" ""
        , small "format_align_right" ""
        , RibbonItem.separator
        , menu "format_line_spacing" ""
        ]
      ]
    ]
  editing <- group "Editing"
    [ column
      [ menu "search" "Find"
      , small "find_replace" "Replace"
      , menu "highlight_alt" "Select"
      ]
    ]
  RibbonTab.create "HOME"
    >>= RibbonTab.withGroup clipboard
    >>= RibbonTab.withGroup font
    >>= RibbonTab.withGroup paragraph
    >>= RibbonTab.withGroup editing

ribbon :: WidgetShowcase -> IO Dom
ribbon model = do
  tabs <- homeTab >>= \tab -> RibbonTabVec.fromList [tab]
  fileButton <- RibbonAppButton.create "FILE"
  Ribbon.create tabs
    >>= Ribbon.withAppButton fileButton
    >>= Ribbon.withActiveTab (fromIntegral (activeTab model))
    >>= Ribbon.dom

onButtonClick
  :: WidgetShowcase -> CallbackInfo -> (WidgetShowcase, Update)
onButtonClick model _ =
  (model { progress = next }, Update_RefreshDom)
  where
    stepped = progress model + 10
    next = if stepped > 100 then 0 else stepped

onCheckboxToggle
  :: WidgetShowcase
  -> CallbackInfo
  -> CheckBoxState
  -> IO (WidgetShowcase, Update)
onCheckboxToggle model _ state = do
  checked <- CheckBoxState.getChecked state
  pure (model { checkboxChecked = checked }, Update_RefreshDom)

spaced :: Dom -> IO Dom
spaced = Dom.withCss "margin-bottom:10px;"

layout :: WidgetShowcase -> LayoutCallbackInfo -> IO Dom
layout model _ = do
  let theme
        | checkboxChecked model = UiTheme_Flora
        | otherwise = UiTheme_Flat
  button <- Button.create "Click me!"
    >>= Button.withTheme theme
    >>= Button.onClick onButtonClick
    >>= Button.dom
    >>= spaced
  checkbox <- CheckBox.create (checkboxChecked model)
    >>= CheckBox.withTheme theme
    >>= CheckBox.onToggle onCheckboxToggle
    >>= CheckBox.dom
    >>= spaced
  bar <- ProgressBar.create (realToFrac (progress model))
    >>= ProgressBar.withTheme theme
    >>= ProgressBar.dom
    >>= spaced
  textInput <- TextInput.create
    >>= TextInput.withPlaceholder "Enter text here..."
    >>= TextInput.withTheme theme
    >>= TextInput.dom
    >>= spaced
  colorInput <- ColorU.create 100 150 200 255
    >>= ColorInput.create
    >>= ColorInput.dom
    >>= spaced
  numberInput <- NumberInput.create 42
    >>= NumberInput.dom
    >>= spaced
  header <- ribbon model
  content <- Dom.createDiv
    >>= Dom.withCss
      "flex-grow:1;overflow:auto;padding:20px;background:white;"
    >>= Dom.withChild button
    >>= Dom.withChild checkbox
    >>= Dom.withChild bar
    >>= Dom.withChild textInput
    >>= Dom.withChild colorInput
    >>= Dom.withChild numberInput
  Dom.createBody
    >>= Dom.withCss
      ("display:flex;flex-direction:column;height:100%;"
        ++ "margin:0;padding:0;font-family:sans-serif;")
    >>= Dom.withChild header
    >>= Dom.withChild content

main :: IO ()
main = do
  window <- WindowCreateOptions.create layout
  AppConfig.create
    >>= App.create (WidgetShowcase 0 25 False)
    >>= App.run window
