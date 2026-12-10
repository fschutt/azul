use std::collections::BTreeMap;

use super::{
    super::{catalog, def},
    backends, print_program,
};
use crate::api::ApiData;
use azul_css::codegen::lang::widget_part;

fn big<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(512 << 20)
        .spawn(f)
        .expect("spawns")
        .join()
        .expect("finishes")
}

#[test]
fn dump_parts_tmp() {
    big(|| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("api.json");
        let api = ApiData::from_str(&std::fs::read_to_string(path).expect("api.json")).expect("parses");
        let version = api.get_version(api.get_latest_version_str().expect("v")).expect("version");
        let defs = def::load_defs(&def::defs_dir()).expect("defs");
        let cat = catalog::build(version, &defs).expect("catalog");
        let mut heads: BTreeMap<(String, String), usize> = BTreeMap::new();
        let mut tails: BTreeMap<(String, String), usize> = BTreeMap::new();
        for w in cat.widgets.iter().filter(|w| w.gap.is_none()) {
            let module = cat.module(w, false).expect("lowers");
            for b in backends() {
                if let super::Snippet::Code(p) = print_program(b.as_ref(), &module) {
                    if w.class == "Button" {
                        println!("@@@ PROGRAM {} / Button\n{}\n@@@ PART\n{}\n@@@ END", b.lang(), p, widget_part(&p));
                    }
                    let part = widget_part(&p);
                    let lines: Vec<&str> = part.lines().collect();
                    for l in lines.iter().take(8) {
                        *heads.entry((b.lang().to_string(), l.to_string())).or_default() += 1;
                    }
                    for l in lines.iter().rev().take(4) {
                        *tails.entry((b.lang().to_string(), l.to_string())).or_default() += 1;
                    }
                }
            }
        }
        for ((lang, line), n) in &heads {
            if *n >= 3 {
                println!("HEAD {lang} x{n}: {line:?}");
            }
        }
        for ((lang, line), n) in &tails {
            if *n >= 3 {
                println!("TAIL {lang} x{n}: {line:?}");
            }
        }
    });
}
