// Three pages, one of them with a value in its address.
// AZ_BACKEND=target/Routes.sdt ./routes writes them as a web app.
#include "azul.h"
#include <stdio.h>
#include <string.h>

static AzString str(const char* s) {
    return AzString_copyFromBytes((const uint8_t*)s, 0, strlen(s));
}

typedef struct { uint32_t visits; } Model;
static void Model_destructor(void* m) { (void)m; }
AZ_REFLECT(Model, Model_destructor);

static AzDom frame(const char* title, const char* text) {
    AzDom nav = AzDom_createNav();
    AzDom_setCss(&nav, str("display: flex; padding: 12px 0;"));
    const char* links[4][2] = {{"/", "Home"}, {"/team/1", "Ada"}, {"/team/2", "Grace"}, {"/about", "About"}};
    for (int i = 0; i < 4; i++) {
        AzDom link = AzDom_createA(str(links[i][0]), str(links[i][1]), AzSmallAriaInfo_label(str(links[i][1])));
        AzDom_setCss(&link, str("color: #0b57d0; margin-right: 16px;"));
        AzDom_addChild(&nav, link);
    }
    AzDom body = AzDom_createBody();
    AzDom_setCss(&body, str("padding: 24px; font-family: sans-serif; font-size: 16px;"));
    AzDom_addChild(&body, nav);
    AzDom_addChild(&body, AzDom_createH1WithText(str(title)));
    AzDom_addChild(&body, AzDom_createPWithText(str(text)));
    return body;
}

static AzDom home(AzRefAny data, AzLayoutCallbackInfo info) {
    (void)data; (void)info;
    return frame("Hello world", "The same program is a window and a web site.");
}

static AzDom about(AzRefAny data, AzLayoutCallbackInfo info) {
    (void)data; (void)info;
    return frame("About", "Each route of the app is a page with an address of its own.");
}

static AzDom member(AzRefAny data, AzLayoutCallbackInfo info) {
    (void)data;
    AzString id = AzLayoutCallbackInfo_getRouteParam(&info, str("id"));
    char text[64];
    snprintf(text, sizeof(text), "Number %.*s", (int)id.vec.len, (const char*)id.vec.ptr);
    const char* name = "Nobody has this number";
    if (id.vec.len == 1 && id.vec.ptr[0] == '1') name = "Ada Lovelace";
    if (id.vec.len == 1 && id.vec.ptr[0] == '2') name = "Grace Hopper";
    AzString_delete(&id);
    return frame(name, text);
}

int main(void) {
    Model model = { 0 };
    AzAppConfig config = AzAppConfig_create();
    AzAppConfig_addRoute(&config, str("/"), home);
    AzAppConfig_addRoute(&config, str("/team/:id"), member);
    AzAppConfig_addRoute(&config, str("/about"), about);
    AzWindowCreateOptions window = AzWindowCreateOptions_create(home);
    window.window_state.title = str("Routes");
    AzApp app = AzApp_create(Model_upcast(model), config);
    AzApp_run(&app, window);
    AzApp_delete(&app);
    return 0;
}
