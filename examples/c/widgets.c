#include "azul.h"
#include <string.h>

#define FILE_COUNT 8

typedef struct {
    bool enable_padding;
    size_t active_tab;
    float progress_value;
    bool checkbox_checked;
    char text_input[256];
    size_t selected_row;
    uint32_t expanded_nodes;
    size_t selected_node;
    size_t sort_column;
} WidgetShowcase;

void WidgetShowcase_destructor(void* m) { }
AZ_REFLECT(WidgetShowcase, WidgetShowcase_destructor);

static const char* ROWS[FILE_COUNT][3] = {
    { "report.pdf",     "120 KB", "PDF"     },
    { "photo.png",      "2.4 MB", "Image"   },
    { "notes.txt",      "4 KB",   "Text"    },
    { "archive.zip",    "88 MB",  "Archive" },
    { "slides.key",     "12 MB",  "Slides"  },
    { "budget.numbers", "340 KB", "Sheet"   },
    { "logo.svg",       "18 KB",  "Vector"  },
    { "readme.md",      "2 KB",   "Text"    },
};

static const char* TREE_LABELS[7] = {
    "Home", "Documents", "report.pdf", "photo.png",
    "notes.txt", "Downloads", "azul-0.2.0.tar.gz",
};

static AzString str(const char* s) {
    return AzString_copyFromBytes(
        (const uint8_t*)s,
        0,
        strlen(s));
}

static AzDom styled(AzDom dom, const char* css) {
    return AzDom_withCss(dom, str(css));
}

static AzDom spaced(AzDom dom) {
    return styled(dom, "margin-bottom: 10px;");
}

static AzOptionUsize some_usize(size_t value) {
    AzOptionUsize opt;
    opt.Some.tag = AzOptionUsize_Tag_Some;
    opt.Some.payload = value;
    return opt;
}

static int compare_rows(size_t a, size_t b, size_t column) {
    return strcmp(ROWS[a][column], ROWS[b][column]);
}

static void sorted_order(size_t column, size_t* out) {
    for (size_t i = 0; i < FILE_COUNT; i++) {
        out[i] = i;
    }
    for (size_t i = 1; i < FILE_COUNT; i++) {
        size_t key = out[i];
        size_t j = i;
        while (j > 0) {
            if (compare_rows(out[j - 1], key, column) <= 0) {
                break;
            }
            out[j] = out[j - 1];
            j--;
        }
        out[j] = key;
    }
}

AzUpdate on_tab_click(
    AzRefAny data,
    AzCallbackInfo info,
    size_t tab_index) {
    WidgetShowcaseRefMut d = WidgetShowcaseRefMut_create(&data);
    if (!WidgetShowcase_downcastMut(&data, &d)) {
        return AzUpdate_DoNothing;
    }
    d.ptr->active_tab = tab_index;
    WidgetShowcaseRefMut_delete(&d);
    return AzUpdate_RefreshDom;
}

AzUpdate on_button_click(AzRefAny data, AzCallbackInfo info) {
    WidgetShowcaseRefMut d = WidgetShowcaseRefMut_create(&data);
    if (!WidgetShowcase_downcastMut(&data, &d)) {
        return AzUpdate_DoNothing;
    }
    d.ptr->progress_value += 10.0;
    if (d.ptr->progress_value > 100.0) {
        d.ptr->progress_value = 0.0;
    }
    WidgetShowcaseRefMut_delete(&d);
    return AzUpdate_RefreshDom;
}

AzUpdate on_list_row_click(
    AzRefAny data,
    AzCallbackInfo info,
    AzListViewState state,
    size_t row_index) {
    WidgetShowcaseRefMut d = WidgetShowcaseRefMut_create(&data);
    if (!WidgetShowcase_downcastMut(&data, &d)) {
        return AzUpdate_DoNothing;
    }
    d.ptr->selected_row = row_index;
    WidgetShowcaseRefMut_delete(&d);
    return AzUpdate_RefreshDom;
}

AzUpdate on_tree_node_click(
    AzRefAny data,
    AzCallbackInfo info,
    size_t node_index) {
    WidgetShowcaseRefMut d = WidgetShowcaseRefMut_create(&data);
    if (!WidgetShowcase_downcastMut(&data, &d)) {
        return AzUpdate_DoNothing;
    }
    d.ptr->selected_node = node_index;
    d.ptr->expanded_nodes ^= (1u << node_index);
    WidgetShowcaseRefMut_delete(&d);
    return AzUpdate_RefreshDom;
}

AzUpdate on_tree_node_toggle(
    AzRefAny data,
    AzCallbackInfo info,
    size_t node_index,
    bool expand) {
    if (node_index >= 32) {
        return AzUpdate_DoNothing;
    }
    WidgetShowcaseRefMut d = WidgetShowcaseRefMut_create(&data);
    if (!WidgetShowcase_downcastMut(&data, &d)) {
        return AzUpdate_DoNothing;
    }
    if (expand) {
        d.ptr->expanded_nodes |= (1u << node_index);
    } else {
        d.ptr->expanded_nodes &= ~(1u << node_index);
    }
    WidgetShowcaseRefMut_delete(&d);
    return AzUpdate_RefreshDom;
}

AzUpdate on_list_column_click(
    AzRefAny data,
    AzCallbackInfo info,
    AzListViewState state,
    size_t column_index) {
    WidgetShowcaseRefMut d = WidgetShowcaseRefMut_create(&data);
    if (!WidgetShowcase_downcastMut(&data, &d)) {
        return AzUpdate_DoNothing;
    }
    d.ptr->sort_column = column_index;
    WidgetShowcaseRefMut_delete(&d);
    return AzUpdate_RefreshDom;
}

AzUpdate on_checkbox_toggle(
    AzRefAny data,
    AzCallbackInfo info,
    AzCheckBoxState state) {
    WidgetShowcaseRefMut d = WidgetShowcaseRefMut_create(&data);
    if (!WidgetShowcase_downcastMut(&data, &d)) {
        return AzUpdate_DoNothing;
    }
    d.ptr->checkbox_checked = state.checked;
    WidgetShowcaseRefMut_delete(&d);
    return AzUpdate_RefreshDom;
}

static AzRibbonButton arrow_button(
    const char* icon,
    const char* label,
    AzRibbonArrow arrow) {
    AzRibbonButton button =
        AzRibbonButton_create(str(icon), str(label));
    return AzRibbonButton_withArrow(button, arrow);
}

static AzRibbonItem small_button(
    const char* icon,
    const char* label) {
    return AzRibbonItem_smallButton(
        AzRibbonButton_create(str(icon), str(label)));
}

static AzRibbonItem menu_button(
    const char* icon,
    const char* label) {
    AzRibbonButton button =
        arrow_button(icon, label, AzRibbonArrow_Menu);
    return AzRibbonItem_smallButton(button);
}

static AzRibbonItem large_button(
    const char* icon,
    const char* label,
    AzRibbonArrow arrow) {
    AzRibbonButton button = arrow_button(icon, label, arrow);
    return AzRibbonItem_largeButton(button);
}

static AzRibbonItem big_button(
    const char* icon,
    const char* label) {
    return large_button(icon, label, AzRibbonArrow_None);
}

static AzRibbonItem column_of(
    const AzRibbonItem* items,
    size_t count) {
    AzRibbonColumn col = AzRibbonColumn_create();
    for (size_t i = 0; i < count; i++) {
        AzRibbonColumn_addItem(&col, items[i]);
    }
    return AzRibbonItem_column(col);
}

static AzRibbonItem row_of(
    const AzRibbonItem* items,
    size_t count) {
    AzRibbonRow row = AzRibbonRow_create();
    for (size_t i = 0; i < count; i++) {
        AzRibbonRow_addItem(&row, items[i]);
    }
    return AzRibbonItem_row(row);
}

static AzRibbonGroup group_of(
    const char* label,
    const AzRibbonItem* items,
    size_t count) {
    AzRibbonGroup g = AzRibbonGroup_create(str(label));
    for (size_t i = 0; i < count; i++) {
        AzRibbonGroup_addItem(&g, items[i]);
    }
    return g;
}

static AzRibbonTab tab_of(
    const char* label,
    const AzRibbonGroup* groups,
    size_t count) {
    AzRibbonTab tab = AzRibbonTab_create(str(label));
    for (size_t i = 0; i < count; i++) {
        AzRibbonTab_addGroup(&tab, groups[i]);
    }
    return tab;
}

static AzRibbonTab home_tab(void) {
    AzRibbonItem clipboard_col[3] = {
        small_button("content_cut", "Cut"),
        small_button("content_copy", "Copy"),
        small_button("format_paint", "Format Painter"),
    };
    AzRibbonItem clipboard_items[2] = {
        large_button(
            "content_paste",
            "Paste",
            AzRibbonArrow_Split),
        column_of(clipboard_col, 3),
    };

    AzRibbonItem font_row1[4] = {
        small_button("text_increase", ""),
        small_button("text_decrease", ""),
        menu_button("text_fields", ""),
        small_button("format_clear", ""),
    };
    AzRibbonItem font_row2[6] = {
        small_button("format_bold", ""),
        small_button("format_italic", ""),
        small_button("format_underlined", ""),
        small_button("strikethrough_s", ""),
        AzRibbonItem_separator(),
        menu_button("format_color_text", ""),
    };
    AzRibbonItem font_col[2] = {
        row_of(font_row1, 4),
        row_of(font_row2, 6),
    };
    AzRibbonItem font_items[1] = { column_of(font_col, 2) };

    AzRibbonItem para_row1[5] = {
        menu_button("format_list_bulleted", ""),
        menu_button("format_list_numbered", ""),
        AzRibbonItem_separator(),
        small_button("format_indent_decrease", ""),
        small_button("format_indent_increase", ""),
    };
    AzRibbonItem para_row2[5] = {
        small_button("format_align_left", ""),
        small_button("format_align_center", ""),
        small_button("format_align_right", ""),
        AzRibbonItem_separator(),
        menu_button("format_line_spacing", ""),
    };
    AzRibbonItem para_col[2] = {
        row_of(para_row1, 5),
        row_of(para_row2, 5),
    };
    AzRibbonItem para_items[1] = { column_of(para_col, 2) };

    AzRibbonItem editing_col[3] = {
        menu_button("search", "Find"),
        small_button("find_replace", "Replace"),
        menu_button("highlight_alt", "Select"),
    };
    AzRibbonItem editing_items[1] = {
        column_of(editing_col, 3),
    };

    AzRibbonGroup groups[4] = {
        group_of("Clipboard", clipboard_items, 2),
        group_of("Font", font_items, 1),
        group_of("Paragraph", para_items, 1),
        group_of("Editing", editing_items, 1),
    };
    return tab_of("HOME", groups, 4);
}

static AzRibbonTab insert_tab(void) {
    AzRibbonItem table_items[1] = {
        large_button("grid_on", "Table", AzRibbonArrow_Menu),
    };
    AzRibbonItem media_items[3] = {
        big_button("image", "Pictures"),
        big_button("insert_chart", "Chart"),
        large_button("category", "Shapes", AzRibbonArrow_Menu),
    };
    AzRibbonGroup groups[2] = {
        group_of("Tables", table_items, 1),
        group_of("Illustrations", media_items, 3),
    };
    return tab_of("INSERT", groups, 2);
}

static AzRibbonTab view_tab(void) {
    AzRibbonItem views[3] = {
        big_button("article", "Read Mode"),
        big_button("description", "Print Layout"),
        big_button("public", "Web Layout"),
    };
    AzRibbonItem zoom[2] = {
        big_button("zoom_in", "Zoom"),
        big_button("fit_screen", "One Page"),
    };
    AzRibbonGroup groups[2] = {
        group_of("Views", views, 3),
        group_of("Zoom", zoom, 2),
    };
    return tab_of("VIEW", groups, 2);
}

static AzDom ribbon_dom(AzRefAny* data, size_t active_tab) {
    AzRibbonTab tabs[3] = {
        home_tab(),
        insert_tab(),
        view_tab(),
    };
    AzRibbon ribbon =
        AzRibbon_create(AzRibbonTabVec_copyFromPtr(tabs, 3));
    AzRibbon_setAppButton(
        &ribbon,
        AzRibbonAppButton_create(str("FILE")));
    AzRibbon_setActiveTab(&ribbon, active_tab);
    AzRibbon_setOnTabClick(
        &ribbon,
        AzRefAny_clone(data),
        on_tab_click);
    return AzRibbon_dom(ribbon);
}

static AzDom file_list(AzRefAny* data, size_t sort_column) {
    size_t order[FILE_COUNT];
    sorted_order(sort_column, order);

    AzString names[3] = {
        str("Name"),
        str("Size"),
        str("Type"),
    };
    AzListView list =
        AzListView_create(AzStringVec_copyFromPtr(names, 3));
    AzListViewRow rows[FILE_COUNT];
    for (size_t r = 0; r < FILE_COUNT; r++) {
        AzDom cells[3];
        for (size_t c = 0; c < 3; c++) {
            AzString text = str(ROWS[order[r]][c]);
            cells[c] = AzDom_createSpanWithText(text);
        }
        rows[r].cells = AzDomVec_copyFromPtr(cells, 3);
        rows[r].height.None.tag =
            AzOptionPixelValueNoPercent_Tag_None;
    }
    AzListView_setRows(
        &list,
        AzListViewRowVec_copyFromPtr(rows, FILE_COUNT));
    AzListView_setSortedBy(&list, some_usize(sort_column));
    AzListView_setOnRowClick(
        &list,
        AzRefAny_clone(data),
        on_list_row_click);
    AzListView_setOnColumnClick(
        &list,
        AzRefAny_clone(data),
        on_list_column_click);
    return styled(
        AzListView_dom(list),
        "flex-grow: 1; overflow-y: auto;");
}

static AzDom file_tree(
    AzRefAny* data,
    uint32_t expanded,
    size_t selected) {
    AzTreeViewNode nodes[7];
    for (size_t i = 0; i < 7; i++) {
        bool open = (expanded & (1u << i)) != 0;
        bool chosen = i == selected;
        nodes[i] = AzTreeViewNode_create(str(TREE_LABELS[i]));
        nodes[i] = AzTreeViewNode_withExpanded(nodes[i], open);
        nodes[i] =
            AzTreeViewNode_withSelected(nodes[i], chosen);
    }
    AzTreeViewNode_addChild(&nodes[1], nodes[2]);
    AzTreeViewNode_addChild(&nodes[1], nodes[3]);
    AzTreeViewNode_addChild(&nodes[1], nodes[4]);
    AzTreeViewNode_addChild(&nodes[5], nodes[6]);
    AzTreeViewNode_addChild(&nodes[0], nodes[1]);
    AzTreeViewNode_addChild(&nodes[0], nodes[5]);

    AzTreeView tree = AzTreeView_create(nodes[0]);
    AzTreeView_setOnNodeClick(
        &tree,
        AzRefAny_clone(data),
        on_tree_node_click);
    AzTreeView_setOnNodeToggle(
        &tree,
        AzRefAny_clone(data),
        on_tree_node_toggle);
    return styled(
        AzTreeView_dom(tree),
        "width: 200px; margin-right: 10px;");
}

static AzDom button_dom(AzRefAny* data, AzUiTheme theme) {
    AzButton button = AzButton_create(str("Click me!"));
    button = AzButton_withTheme(button, theme);
    AzButton_setOnClick(
        &button,
        AzRefAny_clone(data),
        on_button_click);
    return spaced(AzButton_dom(button));
}

static AzDom checkbox_dom(
    AzRefAny* data,
    bool checked,
    AzUiTheme theme) {
    AzCheckBox box = AzCheckBox_create(checked);
    box = AzCheckBox_withTheme(box, theme);
    AzCheckBox_setOnToggle(
        &box,
        AzRefAny_clone(data),
        on_checkbox_toggle);
    return spaced(AzCheckBox_dom(box));
}

static AzDom progress_dom(float value, AzUiTheme theme) {
    AzProgressBar bar = AzProgressBar_create(value);
    bar = AzProgressBar_withTheme(bar, theme);
    return spaced(AzProgressBar_dom(bar));
}

static AzDom text_input_dom(AzUiTheme theme) {
    AzTextInput input = AzTextInput_create();
    input = AzTextInput_withPlaceholder(
        input,
        str("Enter text here..."));
    input = AzTextInput_withTheme(input, theme);
    return spaced(AzTextInput_dom(input));
}

static AzDom color_input_dom(void) {
    AzColorU color = { .r = 100, .g = 150, .b = 200, .a = 255 };
    return spaced(AzColorInput_dom(AzColorInput_create(color)));
}

static AzDom number_input_dom(void) {
    AzNumberInput input = AzNumberInput_create(42.0);
    return spaced(AzNumberInput_dom(input));
}

AzDom layout(AzRefAny data, AzLayoutCallbackInfo info) {
    WidgetShowcaseRef d = WidgetShowcaseRef_create(&data);
    if (!WidgetShowcase_downcastRef(&data, &d)) {
        return AzDom_createBody();
    }

    bool checked = d.ptr->checkbox_checked;
    AzUiTheme theme = AzUiTheme_Flat;
    if (checked) {
        theme = AzUiTheme_Flora;
    }

    AzDom browser = styled(
        AzDom_createDiv(),
        "display: flex; flex-direction: row; "
        "height: 150px; margin-bottom: 10px;");
    AzDom_addChild(
        &browser,
        file_tree(
            &data,
            d.ptr->expanded_nodes,
            d.ptr->selected_node));
    AzDom_addChild(
        &browser,
        file_list(&data, d.ptr->sort_column));

    AzDom content = styled(
        AzDom_createDiv(),
        "flex-grow: 1; padding: 20px; overflow: auto;");
    AzDom_addChild(&content, button_dom(&data, theme));
    AzDom_addChild(
        &content,
        checkbox_dom(&data, checked, theme));
    AzDom_addChild(
        &content,
        progress_dom(d.ptr->progress_value, theme));
    AzDom_addChild(&content, text_input_dom(theme));
    AzDom_addChild(&content, color_input_dom());
    AzDom_addChild(&content, number_input_dom());
    AzDom_addChild(&content, browser);

    AzDom body = styled(
        AzDom_createBody(),
        "display: flex; flex-direction: column; "
        "height: 100%; margin: 0; padding: 0;");
    AzDom_addChild(&body, ribbon_dom(&data, d.ptr->active_tab));
    AzDom_addChild(&body, content);

    WidgetShowcaseRef_delete(&d);
    return body;
}

int main() {
    WidgetShowcase model = {
        .enable_padding = true,
        .active_tab = 0,
        .progress_value = 25.0,
        .checkbox_checked = false,
        .text_input = "",
        .selected_row = 0,
        .expanded_nodes = (1u << 0) | (1u << 1),
        .selected_node = 2,
        .sort_column = 0
    };
    AzRefAny data = WidgetShowcase_upcast(model);

    AzWindowCreateOptions window =
        AzWindowCreateOptions_create(layout);
    window.window_state.title = str("Azul Widgets");
    window.window_state.size.dimensions.width = 900.0;
    window.window_state.size.dimensions.height = 620.0;

    AzAppConfig config = AzAppConfig_create();
    AzApp app = AzApp_create(data, config);
    AzApp_run(&app, window);
    AzApp_delete(&app);
    return 0;
}
