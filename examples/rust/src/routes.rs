// Three pages, one of them with a value in its address. On the desktop they are the views of
// one window; `AZ_BACKEND=target/Routes.sdt ./routes` writes them as a web app.

use azul::{dom::SmallAriaInfo, prelude::*, str::StringPair, vec::StringPairVec};

struct Team {
    names: Vec<&'static str>,
}

/// A link: the browser follows its address, the window switches the route.
fn link(to: &str, text: &str, data: &RefAny) -> Dom {
    Dom::create_a(to, text, SmallAriaInfo::label(text))
        .with_css(
            "color: #0b57d0; margin-right: 16px; cursor: pointer; :hover { color: #a50e0e; }",
        )
        .with_callback(
            EventFilter::Hover(HoverEventFilter::MouseUp),
            RefAny::new(Goto { to: to.to_string(), team: data.clone() }),
            on_link,
        )
}

struct Goto {
    to: String,
    #[allow(dead_code)]
    team: RefAny,
}

extern "C" fn on_link(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(goto) = data.downcast_ref::<Goto>() else {
        return Update::DoNothing;
    };
    match goto.to.strip_prefix("/team/") {
        Some(id) => {
            let id = StringPair { key: "id".into(), value: id.into() };
            info.switch_route("/team/:id", StringPairVec::from_vec(vec![id]));
        }
        None => info.switch_route(goto.to.as_str(), StringPairVec::create()),
    }
    Update::RefreshDom
}

fn frame(title: &str, data: &RefAny, content: Dom) -> Dom {
    let nav = Dom::create_nav()
        .with_css("display: flex; padding: 12px 0;")
        .with_child(link("/", "Home", data))
        .with_child(link("/team/1", "Ada", data))
        .with_child(link("/team/2", "Grace", data))
        .with_child(link("/about", "About", data));
    Dom::create_body()
        .with_css("padding: 24px; font-family: sans-serif; font-size: 16px;")
        .with_child(nav)
        .with_child(Dom::create_h1_with_text(title).with_css("font-size: 28px; margin: 8px 0;"))
        .with_child(content)
}

extern "C" fn home(data: RefAny, _: LayoutCallbackInfo) -> Dom {
    let text = "The same program is a window and a web site.";
    frame("Hello world", &data, Dom::create_p_with_text(text))
}

extern "C" fn about(data: RefAny, _: LayoutCallbackInfo) -> Dom {
    let text = "Each route of the app is a page with an address of its own.";
    frame("About", &data, Dom::create_p_with_text(text))
}

extern "C" fn member(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    let id = info.get_route_param("id");
    let name = data
        .downcast_ref::<Team>()
        .and_then(|team| team.names.get(id.as_str().parse::<usize>().ok()?.checked_sub(1)?).copied())
        .unwrap_or("Nobody has this number");
    frame(name, &data, Dom::create_p_with_text(format!("Number {}", id.as_str()).as_str()))
}

fn main() {
    let mut config = AppConfig::create();
    config.set_app_id("org.example.routes");
    config.add_route("/", home);
    config.add_route("/team/:id", member);
    config.add_route("/about", about);
    let team = Team { names: vec!["Ada Lovelace", "Grace Hopper"] };
    let app = App::create(RefAny::new(team), config);
    let mut window = WindowCreateOptions::create(home);
    window.window_state.title = "Routes".into();
    app.run(window);
}
