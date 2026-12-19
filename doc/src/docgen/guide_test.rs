//! The guide index leads with the widgets page.

use super::{widgets_lead, WIDGETS_PAGE};
use crate::docgen::site_map::SiteMap;

#[test]
fn the_lead_is_the_widgets_page_of_the_site_map() {
    let map = SiteMap::embedded();
    let page = map.page(WIDGETS_PAGE).expect("the site map has the widgets page");
    assert_eq!(page.title, "Widgets");
    assert_eq!(
        widgets_lead(&map),
        format!(
            "<div class=\"guide-grid\">\n<a class=\"guide-card-btn\" href=\"{}\">Widgets</a>\n</div>\n",
            page.href
        ),
    );
}
