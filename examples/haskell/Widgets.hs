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
import qualified Azul.DomVec as DomVec
import qualified Azul.FullWindowState as FullWindowState
import qualified Azul.ListView as ListView
import qualified Azul.ListViewRow as ListViewRow
import qualified Azul.ListViewRowVec as ListViewRowVec
import qualified Azul.LogicalSize as LogicalSize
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
import qualified Azul.StringVec as StringVec
import qualified Azul.TextInput as TextInput
import qualified Azul.TreeView as TreeView
import qualified Azul.TreeViewNode as TreeViewNode
import qualified Azul.WindowCreateOptions
  as WindowCreateOptions
import qualified Azul.WindowSize as WindowSize
import Control.Monad (foldM)
import Data.Bits (bit, complement, testBit, xor, (.&.), (.|.))
import Data.List (sortOn)
import Data.Word (Word32)
import Foreign.C.Types (CFloat, CSize)

data WidgetShowcase = WidgetShowcase
  { activeTab :: Int
  , progress :: Float
  , checkboxChecked :: Bool
  , selectedRow :: Int
  , expandedNodes :: Word32
  , selectedNode :: Int
  , sortColumn :: Int
  }

files :: [[String]]
files =
  [ ["report.pdf", "120 KB", "PDF"]
  , ["photo.png", "2.4 MB", "Image"]
  , ["notes.txt", "4 KB", "Text"]
  , ["archive.zip", "88 MB", "Archive"]
  , ["slides.key", "12 MB", "Slides"]
  , ["budget.numbers", "340 KB", "Sheet"]
  , ["logo.svg", "18 KB", "Vector"]
  , ["readme.md", "2 KB", "Text"]
  ]

columns :: [String]
columns = ["Name", "Size", "Type"]

treeLabels :: [String]
treeLabels =
  [ "Home", "Documents", "report.pdf", "photo.png"
  , "notes.txt", "Downloads", "azul-0.2.0.tar.gz"
  ]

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

big :: String -> String -> IO RibbonItem
big icon label = large icon label RibbonArrow_None

stack :: (i -> a -> IO a) -> [IO i] -> a -> IO a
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

insertTab :: IO RibbonTab
insertTab = do
  tables <- group "Tables"
    [large "grid_on" "Table" RibbonArrow_Menu]
  illustrations <- group "Illustrations"
    [ big "image" "Pictures"
    , big "insert_chart" "Chart"
    , large "category" "Shapes" RibbonArrow_Menu
    ]
  RibbonTab.create "INSERT"
    >>= RibbonTab.withGroup tables
    >>= RibbonTab.withGroup illustrations

viewTab :: IO RibbonTab
viewTab = do
  views <- group "Views"
    [ big "article" "Read Mode"
    , big "description" "Print Layout"
    , big "public" "Web Layout"
    ]
  zoom <- group "Zoom"
    [big "zoom_in" "Zoom", big "fit_screen" "One Page"]
  RibbonTab.create "VIEW"
    >>= RibbonTab.withGroup views
    >>= RibbonTab.withGroup zoom

ribbon :: WidgetShowcase -> IO Dom
ribbon model = do
  tabs <- sequence [homeTab, insertTab, viewTab]
    >>= RibbonTabVec.fromList
  fileButton <- RibbonAppButton.create "FILE"
  Ribbon.create tabs
    >>= Ribbon.withAppButton fileButton
    >>= Ribbon.withActiveTab (fromIntegral (activeTab model))
    >>= Ribbon.onTabClick onTabClick
    >>= Ribbon.dom

onTabClick
  :: WidgetShowcase
  -> CallbackInfo
  -> CSize
  -> (WidgetShowcase, Update)
onTabClick model _ index =
  (model { activeTab = fromIntegral index }, Update_RefreshDom)

onListRowClick
  :: WidgetShowcase
  -> CallbackInfo
  -> ListViewState
  -> CSize
  -> (WidgetShowcase, Update)
onListRowClick model _ _ clicked =
  ( model { selectedRow = fromIntegral clicked }
  , Update_RefreshDom
  )

onListColumnClick
  :: WidgetShowcase
  -> CallbackInfo
  -> ListViewState
  -> CSize
  -> (WidgetShowcase, Update)
onListColumnClick model _ _ clicked =
  ( model { sortColumn = fromIntegral clicked }
  , Update_RefreshDom
  )

onTreeNodeClick
  :: WidgetShowcase
  -> CallbackInfo
  -> CSize
  -> (WidgetShowcase, Update)
onTreeNodeClick model _ node =
  ( model
    { selectedNode = index
    , expandedNodes = expandedNodes model `xor` bit index
    }
  , Update_RefreshDom
  )
  where
    index = fromIntegral node

onTreeNodeToggle
  :: WidgetShowcase
  -> CallbackInfo
  -> CSize
  -> Bool
  -> (WidgetShowcase, Update)
onTreeNodeToggle model _ node expand
  | node >= 32 = (model, Update_DoNothing)
  | otherwise =
    (model { expandedNodes = toggled }, Update_RefreshDom)
  where
    index = fromIntegral node
    open = expandedNodes model
    toggled
      | expand = open .|. bit index
      | otherwise = open .&. complement (bit index)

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

listRow :: [String] -> IO ListViewRow
listRow texts = do
  cells <- mapM Dom.createSpanWithText texts
    >>= DomVec.fromList
  ListViewRow.create cells Nothing

fileList :: WidgetShowcase -> IO Dom
fileList model = do
  rows <- mapM listRow (sortOn (!! key) files)
    >>= ListViewRowVec.fromList
  StringVec.fromList columns
    >>= ListView.create
    >>= ListView.withRows rows
    >>= ListView.withSortedBy (Just (fromIntegral key))
    >>= ListView.onRowClick onListRowClick
    >>= ListView.onColumnClick onListColumnClick
    >>= ListView.dom
    >>= Dom.withCss "flex-grow: 1; overflow-y: auto;"
  where
    key = sortColumn model

treeNode :: WidgetShowcase -> Int -> IO TreeViewNode
treeNode model index =
  TreeViewNode.create (treeLabels !! index)
    >>= TreeViewNode.withExpanded
      (testBit (expandedNodes model) index)
    >>= TreeViewNode.withSelected (index == selectedNode model)

branch
  :: WidgetShowcase
  -> Int
  -> [IO TreeViewNode]
  -> IO TreeViewNode
branch model index children =
  treeNode model index >>= stack TreeViewNode.withChild children

fileTree :: WidgetShowcase -> IO Dom
fileTree model = do
  let node = treeNode model
  root <- branch model 0
    [ branch model 1 [node 2, node 3, node 4]
    , branch model 5 [node 6]
    ]
  TreeView.create root
    >>= TreeView.onNodeClick onTreeNodeClick
    >>= TreeView.onNodeToggle onTreeNodeToggle
    >>= TreeView.dom
    >>= Dom.withCss "width: 200px; margin-right: 10px;"

browser :: WidgetShowcase -> IO Dom
browser model = do
  tree <- fileTree model
  list <- fileList model
  Dom.createDiv
    >>= Dom.withCss
      ("display: flex; flex-direction: row; "
        ++ "height: 150px; margin-bottom: 10px;")
    >>= Dom.withChild tree
    >>= Dom.withChild list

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
  explorer <- browser model
  content <- Dom.createDiv
    >>= Dom.withCss
      "flex-grow:1;overflow:auto;padding:20px;background:white;"
    >>= Dom.withChild button
    >>= Dom.withChild checkbox
    >>= Dom.withChild bar
    >>= Dom.withChild textInput
    >>= Dom.withChild colorInput
    >>= Dom.withChild numberInput
    >>= Dom.withChild explorer
  Dom.createBody
    >>= Dom.withCss
      ("display:flex;flex-direction:column;height:100%;"
        ++ "margin:0;padding:0;font-family:sans-serif;")
    >>= Dom.withChild header
    >>= Dom.withChild content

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
  titled "Azul Widgets" 900 620 window
  AppConfig.create
    >>= App.create (WidgetShowcase 0 25 False 0 3 2 0)
    >>= App.run window
