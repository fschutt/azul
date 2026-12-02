//! The list of programs the first frame warms up (`WARM_UP_FIRST`) against the shader list of an OpenGL ES device.

use std::collections::HashSet;

use webrender_build::shader::{get_shader_features, ShaderFeatureFlags};

use super::WARM_UP_FIRST;

/// The program names a shader list asks for, spelled as `LazilyCompiledShader::program_name` spells them: the shader's name and its features joined by `_`.
fn program_names(flags: ShaderFeatureFlags) -> HashSet<String> {
    let mut names = HashSet::new();
    for (name, configs) in get_shader_features(flags) {
        for config in configs {
            names.insert(if config.is_empty() {
                name.to_owned()
            } else {
                format!("{}_{}", name, config.replace(',', "_"))
            });
        }
    }
    names
}

#[test]
fn every_program_of_the_warm_up_list_is_a_program_of_an_opengl_es_device() {
    let names = program_names(ShaderFeatureFlags::GLES | ShaderFeatureFlags::TEXTURE_EXTERNAL);
    for name in WARM_UP_FIRST.iter() {
        assert!(names.contains(*name), "{name} is not a program of the shader list: the warm-up would skip it for ever");
    }
}

#[test]
fn the_warm_up_list_names_no_program_twice() {
    let mut seen = HashSet::new();
    for name in WARM_UP_FIRST.iter() {
        assert!(seen.insert(*name), "{name} is in the list twice");
    }
}

#[test]
fn the_names_of_the_list_are_what_the_logs_of_a_first_frame_said() {
    // the 19 programs of the first frame of the AzWidgets page on an emulator, minus `gpu_cache_update` (the renderer compiles that one when it is made)
    for logged in [
        "ps_clear",
        "cs_clip_rectangle",
        "cs_blur_ALPHA_TARGET",
        "ps_quad_mask_FAST_PATH",
        "brush_image_ALPHA_PASS_ANTIALIASING_REPETITION_TEXTURE_2D",
        "composite_FAST_PATH_TEXTURE_2D",
    ] {
        assert!(WARM_UP_FIRST.contains(&logged), "{logged} is missing");
    }
}
