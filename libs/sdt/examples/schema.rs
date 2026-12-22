//! Prints the JSON Schema of `azproxy.json`, to write the copy in the repository again after a change of the table of keys (`sitekeys.rs`):
//! `cargo run -q -p azlin-sdt --example schema > azproxy.schema.json && mv azproxy.schema.json libs/sdt/`

fn main() {
    print!("{}", azlin_sdt::siteschema::text_of_schema());
}
