open Azul

type showcase = {
  active_tab : int;
  mutable progress : float;
  mutable checked : bool;
}

let key : showcase RefAny.key = RefAny.key "showcase"

let small icon label =
  RibbonItem.small_button (RibbonButton.create icon label)

let menu icon label =
  RibbonItem.small_button
    (RibbonButton.create ~arrow:RibbonArrow.Menu icon label)

let large icon label arrow =
  RibbonItem.large_button
    (RibbonButton.create ~arrow icon label)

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

let ribbon s =
  Ribbon.create
    ~tabs:(RibbonTabVec.of_list [ home_tab () ])
    ~app_button:(RibbonAppButton.create "FILE")
    ~active_tab:(Unsigned.Size_t.of_int s.active_tab)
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
           number_input ]
  in
  Dom.body ~children:[ ribbon s; content ]
  |> css
       "display:flex;flex-direction:column;height:100%;\
        margin:0;padding:0;font-family:sans-serif;"

let () =
  let showcase =
    { active_tab = 0; progress = 25.0; checked = false }
  in
  let data = RefAny.upcast key showcase in
  let layout = RefAny.lift key layout in
  let window = WindowCreateOptions.create ~layout () in
  let app_config = AppConfig.create () in
  let app = App.create ~data ~app_config () in
  App.run app window
