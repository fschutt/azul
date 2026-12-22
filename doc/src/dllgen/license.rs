pub struct License {
    pub name: String,
    pub version: String,
    pub license_type: String,
    pub authors: Vec<String>,
}

/// The notice of a release: WebRender is compiled into libazul under its own licence, and the MPL-2.0 (section 3.2) wants the place of its source named.
pub fn webrender_notice(version: &str) -> String {
    format!(
        "libazul contains WebRender, which is licensed under the Mozilla Public License 2.0 (MPL-2.0).\r\n\
         The source of this version, with the changes made for azul:\r\n\
         https://github.com/fschutt/azul/tree/{version}/webrender\r\n"
    )
}

/// Format license authors into text
pub fn format_license_authors(dependencies: &[License]) -> String {
    let mut license_txt = String::new();

    for dep in dependencies {
        let authors_str = dep.authors.join(", ");
        license_txt.push_str(&format!(
            "{} v{} licensed {} \r\n    by {}\r\n",
            dep.name, dep.version, dep.license_type, authors_str
        ));
    }

    license_txt
}

#[cfg(test)]
#[path = "license_test.rs"]
mod license_test;
