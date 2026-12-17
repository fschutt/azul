program Widgets;

{$mode delphi}

uses
  ctypes, Azul;

const
  FileCount = 8;
  Spaced = 'margin-bottom:10px;';
  ListCss = 'flex-grow: 1; overflow-y: auto;';
  TreeCss = 'width: 200px; margin-right: 10px;';
  BrowserCss =
    'display: flex; flex-direction: row; ' +
    'height: 150px; margin-bottom: 10px;';
  ContentCss =
    'flex-grow:1;overflow:auto;padding:20px;' +
    'background:white;';
  PageCss =
    'display:flex;flex-direction:column;height:100%;' +
    'margin:0;padding:0;font-family:sans-serif;';
  Files: array[0..FileCount - 1, 0..2] of string = (
    ('report.pdf', '120 KB', 'PDF'),
    ('photo.png', '2.4 MB', 'Image'),
    ('notes.txt', '4 KB', 'Text'),
    ('archive.zip', '88 MB', 'Archive'),
    ('slides.key', '12 MB', 'Slides'),
    ('budget.numbers', '340 KB', 'Sheet'),
    ('logo.svg', '18 KB', 'Vector'),
    ('readme.md', '2 KB', 'Text'));
  ColumnNames: array[0..2] of string = ('Name', 'Size', 'Type');
  TreeLabels: array[0..6] of string = (
    'Home', 'Documents', 'report.pdf', 'photo.png',
    'notes.txt', 'Downloads', 'azul-0.2.0.tar.gz');

type
  TShowcase = class
    ActiveTab: Integer;
    ProgressValue: Single;
    CheckboxChecked: Boolean;
    SelectedRow: Integer;
    ExpandedNodes: Cardinal;
    SelectedNode: Integer;
    SortColumn: Integer;
  end;

  TFileOrder = array[0..FileCount - 1] of Integer;

function NodeBit(Index: csize_t): Cardinal;
begin
  Result := Cardinal(1) shl Index;
end;

procedure SortedOrder(Field: Integer; out Order: TFileOrder);
var
  Start, Slot, Key: Integer;
begin
  for Start := 0 to FileCount - 1 do
    Order[Start] := Start;
  for Start := 1 to FileCount - 1 do
  begin
    Key := Order[Start];
    Slot := Start;
    while (Slot > 0) and
      (Files[Key, Field] < Files[Order[Slot - 1], Field]) do
    begin
      Order[Slot] := Order[Slot - 1];
      Dec(Slot);
    end;
    Order[Slot] := Key;
  end;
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

function Big(const Icon, Caption: string): TAzRibbonItem;
begin
  Result := Large(Icon, Caption, TAzRibbonArrow_None);
end;

function BigMenu(const Icon, Caption: string): TAzRibbonItem;
begin
  Result := Large(Icon, Caption, TAzRibbonArrow_Menu);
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

function InsertTab: TRibbonTab;
begin
  Result := TRibbonTab.Create('INSERT')
    .WithGroup(TRibbonGroup.Create('Tables')
      .WithItem(BigMenu('grid_on', 'Table')))
    .WithGroup(TRibbonGroup.Create('Illustrations')
      .WithItem(Big('image', 'Pictures'))
      .WithItem(Big('insert_chart', 'Chart'))
      .WithItem(BigMenu('category', 'Shapes')));
end;

function ViewTab: TRibbonTab;
begin
  Result := TRibbonTab.Create('VIEW')
    .WithGroup(TRibbonGroup.Create('Views')
      .WithItem(Big('article', 'Read Mode'))
      .WithItem(Big('description', 'Print Layout'))
      .WithItem(Big('public', 'Web Layout')))
    .WithGroup(TRibbonGroup.Create('Zoom')
      .WithItem(Big('zoom_in', 'Zoom'))
      .WithItem(Big('fit_screen', 'One Page')));
end;

function TabClicked(Model: TShowcase;
  Info: TAzCallbackInfo; Index: csize_t): TAzUpdate;
begin
  Model.ActiveTab := Index;
  Result := azRefreshDom;
end;

function RowClicked(Model: TShowcase; Info: TAzCallbackInfo;
  State: TAzListViewState; RowIndex: csize_t): TAzUpdate;
begin
  Model.SelectedRow := RowIndex;
  Result := azRefreshDom;
end;

function ColumnClicked(Model: TShowcase; Info: TAzCallbackInfo;
  State: TAzListViewState; ColumnIndex: csize_t): TAzUpdate;
begin
  Model.SortColumn := ColumnIndex;
  Result := azRefreshDom;
end;

function NodeClicked(Model: TShowcase; Info: TAzCallbackInfo;
  Node: csize_t): TAzUpdate;
begin
  Model.SelectedNode := Node;
  Model.ExpandedNodes := Model.ExpandedNodes xor NodeBit(Node);
  Result := azRefreshDom;
end;

function NodeToggled(Model: TShowcase; Info: TAzCallbackInfo;
  Node: csize_t; Expand: ByteBool): TAzUpdate;
var
  Bit: Cardinal;
begin
  Result := azDoNothing;
  if Node >= 32 then
    Exit;
  Bit := NodeBit(Node);
  if Expand then
    Model.ExpandedNodes := Model.ExpandedNodes or Bit
  else
    Model.ExpandedNodes := Model.ExpandedNodes and not Bit;
  Result := azRefreshDom;
end;

function RibbonDom(Model: TShowcase): TDom;
begin
  Result := TRibbon.Create(TRibbonTabVec.FromList(
    [HomeTab, InsertTab, ViewTab]))
    .WithAppButton(TRibbonAppButton.Create('FILE'))
    .WithActiveTab(Model.ActiveTab)
    .OnTabClick<TShowcase>(TabClicked)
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

function CellsOf(FileIndex: Integer): TDomVec;
var
  Texts: array[0..2] of TDom;
  Field: Integer;
begin
  for Field := 0 to 2 do
    Texts[Field] := TDom.Span(Files[FileIndex, Field]);
  Result := TDomVec.FromList(Texts);
  for Field := 0 to 2 do
    Texts[Field].Free;
end;

function FileRow(FileIndex: Integer): TListViewRow;
var
  Raw: TAzListViewRow;
  Cells: TDomVec;
begin
  Cells := CellsOf(FileIndex);
  Raw.cells := Cells.Release;
  Raw.height := AzOptionPixelValueNoPercent_none;
  Cells.Free;
  Result := TListViewRow.Wrap(Raw);
end;

function FileList(Model: TShowcase): TDom;
var
  Order: TFileOrder;
  Rows: array[0..FileCount - 1] of TListViewRow;
  Index: Integer;
begin
  SortedOrder(Model.SortColumn, Order);
  for Index := 0 to FileCount - 1 do
    Rows[Index] := FileRow(Order[Index]);
  Result := TListView.Create(TStringVec.FromList(ColumnNames))
    .WithRows(TListViewRowVec.FromList(Rows))
    .WithSortedBy(AzOptionUsize_some(Model.SortColumn))
    .OnRowClick<TShowcase>(RowClicked)
    .OnColumnClick<TShowcase>(ColumnClicked)
    .Dom
    .WithCss(ListCss);
  for Index := 0 to FileCount - 1 do
    Rows[Index].Free;
end;

function TreeNode(Model: TShowcase;
  Index: Integer): TTreeViewNode;
begin
  Result := TTreeViewNode.Create(TreeLabels[Index])
    .WithExpanded((Model.ExpandedNodes and NodeBit(Index)) <> 0)
    .WithSelected(Index = Model.SelectedNode);
end;

function FileTree(Model: TShowcase): TDom;
var
  Nodes: array[0..6] of TTreeViewNode;
  Index: Integer;
begin
  for Index := 0 to 6 do
    Nodes[Index] := TreeNode(Model, Index);
  Nodes[1].AddChild(Nodes[2]).AddChild(Nodes[3])
    .AddChild(Nodes[4]);
  Nodes[5].AddChild(Nodes[6]);
  Nodes[0].AddChild(Nodes[1]).AddChild(Nodes[5]);
  Result := TTreeView.Create(Nodes[0])
    .OnNodeClick<TShowcase>(NodeClicked)
    .OnNodeToggle<TShowcase>(NodeToggled)
    .Dom
    .WithCss(TreeCss);
end;

function Browser(Model: TShowcase): TDom;
begin
  Result := TDom.Div_
    .WithCss(BrowserCss)
    .AddChild(FileTree(Model))
    .AddChild(FileList(Model));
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
    .AddChild(NumberInput)
    .AddChild(Browser(Model));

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
  Model.ExpandedNodes := NodeBit(0) or NodeBit(1);
  Model.SelectedNode := 2;

  App := TAzApp<TShowcase>.Create(Model, Layout);
  App.Window.Title := 'Azul Widgets';
  App.Window.Width := 900;
  App.Window.Height := 620;
  App.Run;

  App.Free;
end.
