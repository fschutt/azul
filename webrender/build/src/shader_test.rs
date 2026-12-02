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
