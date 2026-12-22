# Three pages, one of them with a value in its address.
# AZ_BACKEND=target/Routes.sdt python3 routes.py writes them as a web app.
from azul import *

NAMES = {"1": "Ada Lovelace", "2": "Grace Hopper"}
LINKS = [("/", "Home"), ("/team/1", "Ada"), ("/team/2", "Grace"), ("/about", "About")]


class Model:
    pass


def frame(title, text):
    nav = Dom.create_nav().with_css("display: flex; padding: 12px 0;")
    for to, name in LINKS:
        link = Dom.create_a(to, name, SmallAriaInfo.label(name))
        nav = nav.with_child(link.with_css("color: #0b57d0; margin-right: 16px;"))
    return (
        Dom.create_body()
        .with_css("padding: 24px; font-family: sans-serif; font-size: 16px;")
        .with_child(nav)
        .with_child(Dom.create_h1_with_text(title))
        .with_child(Dom.create_p_with_text(text))
    )


def home(data, info):
    return frame("Hello world", "The same program is a window and a web site.")


def about(data, info):
    return frame("About", "Each route of the app is a page with an address of its own.")


def member(data, info):
    number = info.get_route_param("id")
    return frame(NAMES.get(number, "Nobody has this number"), "Number " + number)


if __name__ == "__main__":
    config = AppConfig.create()
    config.add_route("/", home)
    config.add_route("/team/:id", member)
    config.add_route("/about", about)
    window = WindowCreateOptions.create(home)
    App.create(Model(), config).run(window)
