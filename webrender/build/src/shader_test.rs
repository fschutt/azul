//! The text of the shaders and the declarations of external image samplers (video and camera frames, `samplerExternalOES`).
//!
//! The Android emulator's guest GLES layer reacts to the declaration `uniform samplerExternalOES sColor0;` in the text of a shader, whatever the
//! preprocessor skips: a shader of ordinary 2D textures that carries it in a branch its features do not compile (`shared.glsl` has it for the external
//! features) samples nothing from its textures, and the window is black (2026-11-28; the emulator run that replaced the sampler type in those lines drew
//! the page in both GL modes, one that took out the extension directives or the comments did not). The declarations belong in the text of the shaders
//! of external images and in no other.

use super::*;

/// The types of external image samplers.
const EXTERNAL_SAMPLER_TYPES: [&str; 2] = ["samplerExternalOES", "__samplerExternal2DY2YEXT"];

/// The shader sources of the repository: `webrender/core/res/<name>.glsl`.
fn source_of(name: &str) -> Cow<'static, str> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("core")
        .join("res")
        .join(format!("{name}.glsl"));
    Cow::Owned(shader_source_from_file(&path))
}

/// Every feature the engine can ask for on an OpenGL ES device (`renderer/shade.rs` sets them from what the driver says it supports).
fn gles_flags() -> ShaderFeatureFlags {
    ShaderFeatureFlags::GLES
        | ShaderFeatureFlags::ADVANCED_BLEND_EQUATION
        | ShaderFeatureFlags::DUAL_SOURCE_BLENDING
        | ShaderFeatureFlags::DITHERING
        | ShaderFeatureFlags::TEXTURE_EXTERNAL
        | ShaderFeatureFlags::TEXTURE_EXTERNAL_ESSL1
        | ShaderFeatureFlags::TEXTURE_EXTERNAL_BT709
        | ShaderFeatureFlags::DEBUG
}

/// The features of a configuration of `get_shader_features` (`"ALPHA_PASS,TEXTURE_2D"`).
fn features_of(config: &str) -> Vec<&str> {
    config.split(',').filter(|feature| !feature.is_empty()).collect()
}

/// The lines of `text` that declare a sampler of an external image.
fn external_declarations(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| line.trim_start().starts_with("uniform ") && EXTERNAL_SAMPLER_TYPES.iter().any(|kind| line.contains(kind)))
        .collect()
}

/// The text of the main file of a shader through `parser`: the file and its includes, without the prefix of defines.
fn main_text(parser: &mut ShaderSourceParser, name: &str) -> String {
    let mut text = String::new();
    parser.parse(source_of(name), &|file| source_of(file), &mut |piece| text.push_str(piece));
    text
}

#[test]
fn a_shader_without_an_external_feature_declares_no_external_sampler() {
    let shaders = get_shader_features(gles_flags());
    let mut checked = 0;
    for (name, configs) in &shaders {
        for config in configs {
            let features = features_of(config);
            if features.iter().any(|feature| feature.starts_with("TEXTURE_EXTERNAL")) {
                continue;
            }
            let (vertex, fragment) = build_shader_strings(ShaderVersion::GlEs, &features, name, &source_of);
            for (kind, text) in [("vertex", &vertex), ("fragment", &fragment)] {
                let found = external_declarations(text);
                assert!(found.is_empty(), "the {} shader of {} [{}] declares an external sampler: {:?}", kind, name, config, found);
            }
            checked += 1;
        }
    }
    assert!(checked > 40, "only {} programs were looked at: the feature list is not what it was", checked);
}

#[test]
fn a_shader_of_external_images_declares_its_three_samplers_in_both_stages() {
    for (feature, kind) in [
        ("TEXTURE_EXTERNAL", "samplerExternalOES"),
        ("TEXTURE_EXTERNAL_ESSL1", "samplerExternalOES"),
        ("TEXTURE_EXTERNAL_BT709", "__samplerExternal2DY2YEXT"),
    ] {
        let (vertex, fragment) = build_shader_strings(ShaderVersion::GlEs, &[feature], "composite", &source_of);
        for text in [&vertex, &fragment] {
            for sampler in ["sColor0", "sColor1", "sColor2"] {
                let declaration = format!("uniform {kind} {sampler};");
                assert!(text.contains(&declaration), "{}: `{}` is not in the text", feature, declaration);
            }
        }
    }
}

#[test]
fn only_the_declarations_of_external_samplers_are_left_out() {
    // `brush_image` with 2D textures: the file and what it includes, through the plain parser and through the one of its feature set.
    let features = ["TEXTURE_2D", "ALPHA_PASS"];
    let whole = main_text(&mut ShaderSourceParser::new(), "brush_image");
    let kept = main_text(&mut ShaderSourceParser::for_features(&features), "brush_image");
    let dropped: Vec<&str> = whole.lines().filter(|line| declares_external_sampler(line)).collect();
    assert_eq!(dropped.len(), 6, "three samplers of each of two external branches in shared.glsl: {dropped:?}");
    let expected: Vec<&str> = whole.lines().filter(|line| !declares_external_sampler(line)).collect();
    assert_eq!(kept.lines().collect::<Vec<_>>(), expected, "nothing but those lines is left out");
    // The shader of an external feature keeps them all.
    let external = main_text(&mut ShaderSourceParser::for_features(&["TEXTURE_EXTERNAL"]), "brush_image");
    assert_eq!(external, whole);
}

/// The float literals with a suffix (`1.0f`, `2f`, `.5F`) in the code of `text`: comments and the digits of identifiers (`vec4`, `fetch_from_gpu_buffer_2f`) are not literals.
fn suffixed_float_literals(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for line in text.lines() {
        let code = line.split("//").next().unwrap_or("");
        let bytes = code.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let starts_number = bytes[i].is_ascii_digit() || (bytes[i] == b'.' && bytes.get(i + 1).is_some_and(|b| b.is_ascii_digit()));
            let inside_word = i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            if !starts_number || inside_word {
                i += 1;
                continue;
            }
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
                i += 1;
                if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                    i += 1;
                }
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let ends_word = bytes.get(i + 1).is_none_or(|b| !(b.is_ascii_alphanumeric() || *b == b'_'));
            if i < bytes.len() && (bytes[i] == b'f' || bytes[i] == b'F') && ends_word {
                found.push(code[start..=i].to_owned());
            }
        }
    }
    found
}

#[test]
fn a_suffixed_float_literal_is_found_and_an_identifier_with_a_digit_is_not() {
    let text = "a = 1.0f + 2.5; b = fetch_from_gpu_buffer_2f(x); c = vec4(0.0); d = 0x0f; e = .5F; f = 1e-3f; // 3.0f in a comment";
    assert_eq!(suffixed_float_literals(text), vec!["1.0f", ".5F", "1e-3f"]);
}

/// The old SwiftShader GLES library of the Android emulator (`swiftshader_indirect`) made garbage of `device_pixel_scale = 1.0f;` in the vertex stage of the quads: the
/// value of the taken branch was not 1.0, every vertex of the quads that have the flag was at one point and no rounded-rect fill of a page was drawn. The literal is the only
/// one of the shaders with a suffix (valid in ESSL 3.00, never needed); the shaders spell their literals without one.
#[test]
fn no_shader_writes_a_float_literal_with_a_suffix() {
    let shaders = get_shader_features(gles_flags());
    let mut checked = 0;
    for (name, configs) in &shaders {
        for config in configs {
            let features = features_of(config);
            let (vertex, fragment) = build_shader_strings(ShaderVersion::GlEs, &features, name, &source_of);
            for (kind, text) in [("vertex", &vertex), ("fragment", &fragment)] {
                let found = suffixed_float_literals(text);
                assert!(found.is_empty(), "the {} shader of {} [{}] has float literals with a suffix: {:?}", kind, name, config, found);
            }
            checked += 1;
        }
    }
    assert!(checked > 40, "only {} programs were looked at: the feature list is not what it was", checked);
}
