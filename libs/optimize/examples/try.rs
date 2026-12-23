//! `try score PICTURE OTHER`: how alike two pictures look. `try FILE...`: what AVIF and WebP make of pictures at some strengths, how much they lose, and how long it takes.
use azlin_optimize::{avif::{threads as threads_of, write as avif, How}, look::alike, picture::{forms, Form, Wish}, read::{read, Pixels}};
use std::time::Instant;
fn webp(p: &Pixels) -> Vec<u8> {
    let mut out = Vec::new();
    let e = image_webp::WebPEncoder::new(&mut out);
    let rgb: Vec<u8> = p.rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    if p.alpha { e.encode(&p.rgba, p.width as u32, p.height as u32, image_webp::ColorType::Rgba8).unwrap(); } else { e.encode(&rgb, p.width as u32, p.height as u32, image_webp::ColorType::Rgb8).unwrap(); }
    out
}
fn said(form: &Form) -> String {
    match form {
        Form::Made(bytes) => format!("{} bytes", bytes.len()),
        Form::NotSmaller | Form::LooksDifferent | Form::NotTried(_) | Form::Refused => format!("{form:?}"),
    }
}
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [word, a, b] = &args[..] {
        if word == "score" {
            let (a, b) = (read(&std::fs::read(a).unwrap()).unwrap(), read(&std::fs::read(b).unwrap()).unwrap());
            println!("{:.1?}", alike(&a.rgba, &b.rgba, a.width, a.height, a.alpha));
            return;
        }
    }
    let threads = 4;
    for path in std::env::args().skip(1) {
        let bytes = std::fs::read(&path).unwrap();
        let t = Instant::now();
        let p = match read(&bytes) { Ok(p) => p, Err(why) => { println!("{path}: {why:?}"); continue } };
        println!("{path}: {} bytes {}x{} exact {} halved {} alpha {} {:.0} ms", bytes.len(), p.width, p.height, p.exact, p.halved, p.alpha, t.elapsed().as_millis());
        for threads in [4, 1] { let t = Instant::now(); let f = forms(bytes.clone(), Wish { loss: true, threads }).unwrap(); println!("  forms with {threads} threads: avif {} webp {} in {:.1} s", said(&f.avif), said(&f.webp), t.elapsed().as_secs_f64()); }
        if std::env::var_os("SHORT").is_some() { continue; }
        for speed in [6u8, 8, 10] { for quantizer in [40usize, 70, 100, 130] {
            let t = Instant::now();
            let m = avif(&p.rgba, p.width, p.height, p.alpha, How { quantizer, speed, halved: p.halved, display_p3: false, threads }, &threads_of(threads).unwrap()).unwrap();
            let e = t.elapsed(); let t = Instant::now();
            let s = alike(&p.rgba, &m.rgba, p.width, p.height, p.alpha);
            println!("  avif speed {speed} q {quantizer:3}: {:8} bytes {:4.0}%  {:.1?}  {:.1} s, look {:.1} s", m.file.len(), 100.0 * m.file.len() as f64 / bytes.len() as f64, s, e.as_secs_f64(), t.elapsed().as_secs_f64());
            if quantizer == 70 && speed == 8 { std::fs::write(format!("{}.avif", path.rsplit('/').next().unwrap()), &m.file).unwrap(); }
        } }
        let t = Instant::now(); let w = webp(&p); let e = t.elapsed();
        println!("  webp without loss: {:8} bytes {:4.0}%  {:.1} s", w.len(), 100.0 * w.len() as f64 / bytes.len() as f64, e.as_secs_f64());
    }
}
