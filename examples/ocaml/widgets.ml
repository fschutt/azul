open Azul

type showcase = {
  mutable active_tab : int;
  mutable progress : float;
  mutable checked : bool;
  mutable selected_row : int;
  mutable expanded_nodes : int;
  mutable selected_node : int;
  mutable sort_column : int;
}

let key : showcase RefAny.key = RefAny.key "showcase"

let files =
  [| [| "report.pdf"; "120 KB"; "PDF" |];
     [| "photo.png"; "2.4 MB"; "Image" |];
     [| "notes.txt"; "4 KB"; "Text" |];
     [| "archive.zip"; "88 MB"; "Archive" |];
     [| "slides.key"; "12 MB"; "Slides" |];
     [| "budget.numbers"; "340 KB"; "Sheet" |];
     [| "logo.svg"; "18 KB"; "Vector" |];
     [| "readme.md"; "2 KB"; "Text" |] |]

let column_names = [ "Name"; "Size"; "Type" ]

let tree_labels =
  [| "Home"; "Documents"; "report.pdf"; "photo.png";
     "notes.txt"; "Downloads"; "azul-0.2.0.tar.gz" |]

let sorted_order column =
  let by_text a b =
    Stdlib.String.compare files.(a).(column) files.(b).(column)
  in
  List.stable_sort by_text
    (List.init (Array.length files) Fun.id)

let small icon label =
  RibbonItem.small_button (RibbonButton.create icon label)

let menu icon label =
  RibbonItem.small_button
    (RibbonButton.create ~arrow:RibbonArrow.Menu icon label)

let large icon label arrow =
  RibbonItem.large_button
    (RibbonButton.create ~arrow icon label)

let big icon label = large icon label RibbonArrow.None

let with_items add items box = List.fold_left add box items

let column items =
  RibbonColumn.create ()
  |> with_items RibbonColumn.with_item items
  |> RibbonItem.column

let row items =
  RibbonRow.create ()
  |> with_items RibbonRow.with_item items
  |> RibbonItem.row

let group name items =
  RibbonGroup.create name
  |> with_items RibbonGroup.with_item items

let home_tab () =
  let clipboard =
    group "Clipboard"
      [ large "content_paste" "Paste" RibbonArrow.Split;
        column
          [ small "content_cut" "Cut";
            small "content_copy" "Copy";
            small "format_paint" "Format Painter" ] ]
  in
  let font =
    group "Font"
      [ column
          [ row
              [ small "text_increase" "";
                small "text_decrease" "";
                menu "text_fields" "";
                small "format_clear" "" ];
            row
              [ small "format_bold" "";
                small "format_italic" "";
                small "format_underlined" "";
                small "strikethrough_s" "";
                RibbonItem.separator ();
                menu "format_color_text" "" ] ] ]
  in
  let paragraph =
    group "Paragraph"
      [ column
          [ row
              [ menu "format_list_bulleted" "";
                menu "format_list_numbered" "";
                RibbonItem.separator ();
                small "format_indent_decrease" "";
                small "format_indent_increase" "" ];
            row
              [ small "format_align_left" "";
                small "format_align_center" "";
                small "format_align_right" "";
                RibbonItem.separator ();
                menu "format_line_spacing" "" ] ] ]
  in
  let editing =
    group "Editing"
      [ column
          [ menu "search" "Find";
            small "find_replace" "Replace";
            menu "highlight_alt" "Select" ] ]
  in
  RibbonTab.create "HOME"
  |> with_items RibbonTab.with_group
       [ clipboard; font; paragraph; editing ]

let insert_tab () =
  let tables =
    group "Tables" [ large "grid_on" "Table" RibbonArrow.Menu ]
  in
  let illustrations =
    group "Illustrations"
      [ big "image" "Pictures";
        big "insert_chart" "Chart";
        large "category" "Shapes" RibbonArrow.Menu ]
  in
  RibbonTab.create "INSERT"
  |> with_items RibbonTab.with_group [ tables; illustrations ]

let view_tab () =
  let views =
    group "Views"
      [ big "article" "Read Mode";
        big "description" "Print Layout";
        big "public" "Web Layout" ]
  in
  let zoom =
    group "Zoom"
      [ big "zoom_in" "Zoom"; big "fit_screen" "One Page" ]
  in
  RibbonTab.create "VIEW"
  |> with_items RibbonTab.with_group [ views; zoom ]

let index_of pointer =
  Unsigned.Size_t.to_int
    Ctypes.(!@(from_voidp size_t pointer))

let flag_of pointer = Ctypes.(!@(from_voidp bool pointer))

let on_tab_click s (_ : CallbackInfo.t) index =
  s.active_tab <- index_of index;
  Update.RefreshDom

let on_list_row_click s (_ : CallbackInfo.t)
    (_ : ListViewState.t) index =
  s.selected_row <- index_of index;
  Update.RefreshDom

let on_list_column_click s (_ : CallbackInfo.t)
    (_ : ListViewState.t) index =
  s.sort_column <- index_of index;
  Update.RefreshDom

let on_tree_node_click s (_ : CallbackInfo.t) index =
  let node = index_of index in
  s.selected_node <- node;
  s.expanded_nodes <- s.expanded_nodes lxor (1 lsl node);
  Update.RefreshDom

let on_tree_node_toggle s (_ : CallbackInfo.t) index expand =
  let node = index_of index in
  if node >= 32 then Update.DoNothing
  else begin
    let bit = 1 lsl node in
    s.expanded_nodes <-
      (if flag_of expand then s.expanded_nodes lor bit
       else s.expanded_nodes land lnot bit);
    Update.RefreshDom
  end

let ribbon s =
  Ribbon.create
    ~tabs:
      (RibbonTabVec.of_list
         [ home_tab (); insert_tab (); view_tab () ])
    ~app_button:(RibbonAppButton.create "FILE")
    ~active_tab:(Unsigned.Size_t.of_int s.active_tab)
    ~on_tab_click:(RefAny.bind key s on_tab_click)
    ()

let on_button_click s (_ : CallbackInfo.t) =
  s.progress <- s.progress +. 10.0;
  if s.progress > 100.0 then s.progress <- 0.0;
  Update.RefreshDom

let on_checkbox_toggle s (_ : CallbackInfo.t) state =
  s.checked <- CheckBoxState.get_checked state;
  Update.RefreshDom

let css style dom = Dom.with_css dom style

let children kids dom = List.fold_left Dom.with_child dom kids

let spaced = css "margin-bottom:10px;"

let file_row index =
  ListViewRow.create
    ~cells:
      (DomVec.of_list
         (List.map Dom.create_span_with_text
            (Array.to_list files.(index))))
    ~height:None

let file_list s =
  ListView.create
    ~columns:(StringVec.of_list column_names)
    ~rows:
      (ListViewRowVec.of_list
         (List.map file_row (sorted_order s.sort_column)))
    ~sorted_by:(Some (Unsigned.Size_t.of_int s.sort_column))
    ~on_row_click:(RefAny.bind key s on_list_row_click)
    ~on_column_click:(RefAny.bind key s on_list_column_click)
    ()
  |> css "flex-grow: 1; overflow-y: auto;"

let tree_node s index =
  TreeViewNode.create
    ~expanded:(s.expanded_nodes land (1 lsl index) <> 0)
    ~selected:(index = s.selected_node)
    tree_labels.(index)

let with_children parent kids =
  List.fold_left TreeViewNode.with_child parent kids

let file_tree s =
  let node = tree_node s in
  let documents =
    with_children (node 1) [ node 2; node 3; node 4 ]
  in
  let downloads = with_children (node 5) [ node 6 ] in
  let root = with_children (node 0) [ documents; downloads ] in
  TreeView.create ~root
    ~on_node_click:(RefAny.bind key s on_tree_node_click)
    ~on_node_toggle:(RefAny.bind key s on_tree_node_toggle)
    ()
  |> css "width: 200px; margin-right: 10px;"

let browser s =
  Dom.create_div ()
  |> css
       "display: flex; flex-direction: row; \
        height: 150px; margin-bottom: 10px;"
  |> children [ file_tree s; file_list s ]

let layout s (_ : LayoutCallbackInfo.t) =
  let theme =
    if s.checked then UiTheme.Flora else UiTheme.Flat
  in
  let button =
    Button.create ~theme
      ~on_click:(RefAny.bind key s on_button_click)
      "Click me!"
    |> spaced
  in
  let checkbox =
    CheckBox.create ~theme
      ~on_toggle:(RefAny.bind key s on_checkbox_toggle)
      s.checked
    |> spaced
  in
  let progress =
    ProgressBar.create ~theme s.progress |> spaced
  in
  let text_input =
    TextInput.create ~placeholder:"Enter text here..." ~theme ()
    |> spaced
  in
  let color_input =
    let u8 = Unsigned.UInt8.of_int in
    let color =
      ColorU.create (u8 100) (u8 150) (u8 200) (u8 255)
    in
    ColorInput.create ~color () |> spaced
  in
  let number_input = NumberInput.create 42.0 |> spaced in
  let content =
    Dom.create_div ()
    |> css
         "flex-grow:1;overflow:auto;padding:20px;\
          background:white;"
    |> children
         [ button; checkbox; progress; text_input; color_input;
           number_input; browser s ]
  in
  Dom.body ~children:[ ribbon s; content ]
  |> css
       "display:flex;flex-direction:column;height:100%;\
        margin:0;padding:0;font-family:sans-serif;"

let titled title width height window =
  WindowCreateOptions.update_window_state window (fun state ->
      FullWindowState.set_title state title;
      FullWindowState.update_size state (fun size ->
          let dimensions = LogicalSize.create width height in
          WindowSize.set_dimensions size dimensions))

let () =
  let showcase =
    { active_tab = 0;
      progress = 25.0;
      checked = false;
      selected_row = 0;
      expanded_nodes = (1 lsl 0) lor (1 lsl 1);
      selected_node = 2;
      sort_column = 0 }
  in
  let data = RefAny.upcast key showcase in
  let layout = RefAny.lift key layout in
  let window = WindowCreateOptions.create ~layout () in
  titled "Azul Widgets" 900.0 620.0 window;
  let app_config = AppConfig.create () in
  let app = App.create ~data ~app_config () in
  App.run app window
