program Widgets;

{$mode delphi}

uses
  Azul;

const
  Spaced = 'margin-bottom:10px;';
  ContentCss =
    'flex-grow:1;overflow:auto;padding:20px;' +
    'background:white;';
  PageCss =
    'display:flex;flex-direction:column;height:100%;' +
    'margin:0;padding:0;font-family:sans-serif;';

type
  TShowcase = class
    ActiveTab: Integer;
    ProgressValue: Single;
    CheckboxChecked: Boolean;
  end;

function MakeButton(const Icon, Caption: string;
  Arrow: TAzRibbonArrow): TAzRibbonButton;
var
  Wrapper: TRibbonButton;
begin
  Wrapper := TRibbonButton.Create(Icon, Caption)
    .WithArrow(Arrow);
  Result := Wrapper.Release;
  Wrapper.Free;
end;

function Small(const Icon, Caption: string): TAzRibbonItem;
begin
  Result := AzRibbonItemSmallButton(
    MakeButton(Icon, Caption, TAzRibbonArrow_None));
end;

function Menu(const Icon, Caption: string): TAzRibbonItem;
begin
  Result := AzRibbonItemSmallButton(
    MakeButton(Icon, Caption, TAzRibbonArrow_Menu));
end;

function Large(const Icon, Caption: string;
  Arrow: TAzRibbonArrow): TAzRibbonItem;
begin
  Result := AzRibbonItemLargeButton(
    MakeButton(Icon, Caption, Arrow));
end;

function Column(
  const Items: array of TAzRibbonItem): TAzRibbonItem;
var
  Stack: TRibbonColumn;
  Item: TAzRibbonItem;
begin
  Stack := TRibbonColumn.Create;
  for Item in Items do
    Stack.AddItem(Item);
  Result := AzRibbonItemColumn(Stack.Release);
  Stack.Free;
end;

function Row(
  const Items: array of TAzRibbonItem): TAzRibbonItem;
var
  Stack: TRibbonRow;
  Item: TAzRibbonItem;
begin
  Stack := TRibbonRow.Create;
  for Item in Items do
    Stack.AddItem(Item);
  Result := AzRibbonItemRow(Stack.Release);
  Stack.Free;
end;

function ClipboardGroup: TRibbonGroup;
begin
  Result := TRibbonGroup.Create('Clipboard')
    .WithItem(Large('content_paste', 'Paste', azSplit))
    .WithItem(Column([
      Small('content_cut', 'Cut'),
      Small('content_copy', 'Copy'),
      Small('format_paint', 'Format Painter')]));
end;

function FontGroup: TRibbonGroup;
var
  Top, Bottom: TAzRibbonItem;
begin
  Top := Row([
    Small('text_increase', ''),
    Small('text_decrease', ''),
    Menu('text_fields', ''),
    Small('format_clear', '')]);
  Bottom := Row([
    Small('format_bold', ''),
    Small('format_italic', ''),
    Small('format_underlined', ''),
    Small('strikethrough_s', ''),
    AzRibbonItemSeparator,
    Menu('format_color_text', '')]);
  Result := TRibbonGroup.Create('Font')
    .WithItem(Column([Top, Bottom]));
end;

function ParagraphGroup: TRibbonGroup;
var
  Top, Bottom: TAzRibbonItem;
begin
  Top := Row([
    Menu('format_list_bulleted', ''),
    Menu('format_list_numbered', ''),
    AzRibbonItemSeparator,
    Small('format_indent_decrease', ''),
    Small('format_indent_increase', '')]);
  Bottom := Row([
    Small('format_align_left', ''),
    Small('format_align_center', ''),
    Small('format_align_right', ''),
    AzRibbonItemSeparator,
    Menu('format_line_spacing', '')]);
  Result := TRibbonGroup.Create('Paragraph')
    .WithItem(Column([Top, Bottom]));
end;

function EditingGroup: TRibbonGroup;
begin
  Result := TRibbonGroup.Create('Editing')
    .WithItem(Column([
      Menu('search', 'Find'),
      Small('find_replace', 'Replace'),
      Menu('highlight_alt', 'Select')]));
end;

function HomeTab: TRibbonTab;
begin
  Result := TRibbonTab.Create('HOME')
    .WithGroup(ClipboardGroup)
    .WithGroup(FontGroup)
    .WithGroup(ParagraphGroup)
    .WithGroup(EditingGroup);
end;

function RibbonDom(Model: TShowcase): TDom;
begin
  Result := TRibbon.Create(TRibbonTabVec.FromItem(HomeTab))
    .WithAppButton(TRibbonAppButton.Create('FILE'))
    .WithActiveTab(Model.ActiveTab)
    .Dom;
end;

function OnButtonClick(Model: TShowcase;
  Info: TAzCallbackInfo): TAzUpdate;
begin
  Model.ProgressValue := Model.ProgressValue + 10.0;
  if Model.ProgressValue > 100.0 then
    Model.ProgressValue := 0.0;
  Result := azRefreshDom;
end;

function OnCheckBoxToggle(Model: TShowcase;
  Info: TAzCallbackInfo;
  State: TAzCheckBoxState): TAzUpdate;
begin
  Model.CheckboxChecked := State.checked;
  Result := azRefreshDom;
end;

function Layout(Model: TShowcase;
  Info: TAzLayoutCallbackInfo): TDom;
var
  Theme: TAzUiTheme;
  Color: TAzColorU;
  Button, CheckBox, Progress: TDom;
  TextInput, ColorInput, NumberInput: TDom;
  Content: TDom;
begin
  if Model.CheckboxChecked then
    Theme := azFlora
  else
    Theme := azFlat;

  Button := TButton.Create('Click me!')
    .WithTheme(Theme)
    .OnClick<TShowcase>(OnButtonClick)
    .Dom
    .WithCss(Spaced);

  CheckBox := TCheckBox.Create(Model.CheckboxChecked)
    .WithTheme(Theme)
    .OnToggle<TShowcase>(OnCheckBoxToggle)
    .Dom
    .WithCss(Spaced);

  Progress := TProgressBar.Create(Model.ProgressValue)
    .WithTheme(Theme)
    .Dom
    .WithCss(Spaced);

  TextInput := TTextInput.Create
    .WithPlaceholder('Enter text here...')
    .WithTheme(Theme)
    .Dom
    .WithCss(Spaced);

  Color := AzColorUCreate(100, 150, 200, 255);
  ColorInput := TColorInput.Create(Color)
    .Dom
    .WithCss(Spaced);

  NumberInput := TNumberInput.Create(42.0)
    .Dom
    .WithCss(Spaced);

  Content := TDom.Div_
    .WithCss(ContentCss)
    .AddChild(Button)
    .AddChild(CheckBox)
    .AddChild(Progress)
    .AddChild(TextInput)
    .AddChild(ColorInput)
    .AddChild(NumberInput);

  Result := TDom.Body
    .WithCss(PageCss)
    .AddChild(RibbonDom(Model))
    .AddChild(Content);
end;

var
  Model: TShowcase;
  App: TAzApp<TShowcase>;
begin
  Model := TShowcase.Create;
  Model.ProgressValue := 25.0;

  App := TAzApp<TShowcase>.Create(Model, Layout);
  App.Run;

  App.Free;
end.
