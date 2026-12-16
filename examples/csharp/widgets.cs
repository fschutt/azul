using Azul;

const string Spacing = "margin-bottom:10px;";
const string ContentStyle =
    "flex-grow:1;overflow:auto;" +
    "padding:20px;background:white;";
const string PageStyle =
    "display:flex;flex-direction:column;" +
    "height:100%;margin:0;padding:0;" +
    "font-family:sans-serif;";

var model = new WidgetShowcase();
using var app = App.Create(model, AppConfig.Create());
app.Run(WindowCreateOptions.Create<WidgetShowcase>(Layout));

static AzRibbonItem SmallButton(string icon, string label)
{
    var button = RibbonButton.Create(icon, label);
    return RibbonItemHelpers.SmallButton(button);
}

static AzRibbonItem MenuButton(string icon, string label)
{
    var button = RibbonButton.Create(icon, label)
        .WithArrow(RibbonArrow.Menu);
    return RibbonItemHelpers.SmallButton(button);
}

static AzRibbonItem LargeButton(
    string icon,
    string label,
    RibbonArrow arrow)
{
    var button = RibbonButton.Create(icon, label)
        .WithArrow(arrow);
    return RibbonItemHelpers.LargeButton(button);
}

static AzRibbonItem ColumnOf(params AzRibbonItem[] items)
{
    var column = RibbonColumn.Create();
    foreach (var item in items)
    {
        column.AddItem(item);
    }
    return RibbonItemHelpers.Column(column);
}

static AzRibbonItem RowOf(params AzRibbonItem[] items)
{
    var row = RibbonRow.Create();
    foreach (var item in items)
    {
        row.AddItem(item);
    }
    return RibbonItemHelpers.Row(row);
}

static RibbonTab HomeTab()
{
    var paste = LargeButton(
        "content_paste",
        "Paste",
        RibbonArrow.Split);
    var clipboard = RibbonGroup.Create("Clipboard")
        .WithItem(paste)
        .WithItem(ColumnOf(
            SmallButton("content_cut", "Cut"),
            SmallButton("content_copy", "Copy"),
            SmallButton("format_paint", "Format Painter")));

    var font = RibbonGroup.Create("Font")
        .WithItem(ColumnOf(
            RowOf(
                SmallButton("text_increase", ""),
                SmallButton("text_decrease", ""),
                MenuButton("text_fields", ""),
                SmallButton("format_clear", "")),
            RowOf(
                SmallButton("format_bold", ""),
                SmallButton("format_italic", ""),
                SmallButton("format_underlined", ""),
                SmallButton("strikethrough_s", ""),
                RibbonItemHelpers.Separator(),
                MenuButton("format_color_text", ""))));

    var paragraph = RibbonGroup.Create("Paragraph")
        .WithItem(ColumnOf(
            RowOf(
                MenuButton("format_list_bulleted", ""),
                MenuButton("format_list_numbered", ""),
                RibbonItemHelpers.Separator(),
                SmallButton("format_indent_decrease", ""),
                SmallButton("format_indent_increase", "")),
            RowOf(
                SmallButton("format_align_left", ""),
                SmallButton("format_align_center", ""),
                SmallButton("format_align_right", ""),
                RibbonItemHelpers.Separator(),
                MenuButton("format_line_spacing", ""))));

    var editing = RibbonGroup.Create("Editing")
        .WithItem(ColumnOf(
            MenuButton("search", "Find"),
            SmallButton("find_replace", "Replace"),
            MenuButton("highlight_alt", "Select")));

    return RibbonTab.Create("HOME")
        .WithGroup(clipboard)
        .WithGroup(font)
        .WithGroup(paragraph)
        .WithGroup(editing);
}

static Dom RibbonDom(WidgetShowcase data) =>
    Ribbon.Create(RibbonTabVec.FromList(HomeTab()))
        .WithAppButton(RibbonAppButton.Create("FILE"))
        .WithActiveTab(data.ActiveTab)
        .Dom();

static Dom Layout(WidgetShowcase data, LayoutCallbackInfo info)
{
    var theme = data.IsChecked ? UiTheme.Flora : UiTheme.Flat;

    var button = Button.Create("Click me!")
        .WithTheme(theme)
        .OnClick(data, OnButtonClick)
        .Dom()
        .WithCss(Spacing);

    var checkbox = CheckBox.Create(data.IsChecked)
        .WithTheme(theme)
        .OnToggle(data, OnCheckboxToggle)
        .Dom()
        .WithCss(Spacing);

    var progress = ProgressBar.Create(data.ProgressValue)
        .WithTheme(theme)
        .Dom()
        .WithCss(Spacing);

    var textInput = TextInput.Create()
        .WithPlaceholder("Enter text here...")
        .WithTheme(theme)
        .Dom()
        .WithCss(Spacing);

    var color = ColorU.Create(100, 150, 200, 255);
    var colorInput = ColorInput.Create(color)
        .Dom()
        .WithCss(Spacing);

    var numberInput = NumberInput.Create(42f)
        .Dom()
        .WithCss(Spacing);

    var content = Dom.CreateDiv()
        .WithCss(ContentStyle)
        .WithChild(button)
        .WithChild(checkbox)
        .WithChild(progress)
        .WithChild(textInput)
        .WithChild(colorInput)
        .WithChild(numberInput);

    return Dom.CreateBody()
        .WithCss(PageStyle)
        .WithChild(RibbonDom(data))
        .WithChild(content);
}

static Update OnButtonClick(
    WidgetShowcase data,
    CallbackInfo info)
{
    data.ProgressValue += 10f;
    if (data.ProgressValue > 100f)
    {
        data.ProgressValue = 0f;
    }
    return Update.RefreshDom;
}

static Update OnCheckboxToggle(
    WidgetShowcase data,
    CallbackInfo info,
    AzCheckBoxState state)
{
    data.IsChecked = state.@checked;
    return Update.RefreshDom;
}

class WidgetShowcase
{
    public nuint ActiveTab = 0;
    public float ProgressValue = 25f;
    public bool IsChecked;
}
