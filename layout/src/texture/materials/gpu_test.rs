//! What a finished picture is judged by: where it is looked at, and what is
//! the material and what is not. (The draw itself, over a GL that does wrong:
//! `tests/a_material_the_gpu_draws_is_never_black.rs`; on a GPU:
//! `material_gpu_tests` in `azul-dll`.)

use super::*;

/// The block at `share` of a surface of `size` at `origin` in the window.
fn block(share: [f32; 2], size: [usize; 2], origin: [i32; 2]) -> Block {
    let block = Block::around(share, size, origin);
    for axis in 0..2 {
        assert!(
            block.size[axis] > 0 && block.at[axis] + block.size[axis] <= size[axis],
            "{block:?} lies in the surface {size:?}"
        );
    }
    block
}

#[test]
fn a_surface_is_looked_at_inside_one_tile_of_its_grain() {
    for origin in [[0, 0], [7, 45], [-19, 1003]] {
        for share in LOOKED_AT {
            let block = block(share, [400, 300], origin);
            for axis in 0..2 {
                let first = origin[axis] + block.at[axis] as i32;
                let last = first + block.size[axis] as i32 - 1;
                let tile = shade::TILE as i32;
                assert_eq!(
                    first.div_euclid(tile),
                    last.div_euclid(tile),
                    "{block:?} at {origin:?} touches two tiles"
                );
            }
        }
    }
}

#[test]
fn a_surface_smaller_than_the_block_is_looked_at_whole() {
    let block = block([0.5, 0.5], [3, 1], [30, 31]);
    assert_eq!(
        block,
        Block {
            at: [0, 0],
            size: [3, 1]
        }
    );
}

#[test]
fn black_and_empty_are_no_material_whatever_its_colour() {
    let black = [0, 0, 0, 255];
    let empty = [0; 4];
    for wanted in [[232, 237, 244, 255], [120, 60, 30, 255], [24, 22, 20, 255]] {
        for metal in [false, true] {
            assert!(!is_the_material(black, wanted, metal), "black for {wanted:?}");
            assert!(!is_the_material(empty, wanted, metal), "nothing for {wanted:?}");
            assert!(is_the_material(wanted, wanted, metal));
        }
        // What two shaders round differently is the same picture.
        let near = [wanted[0] + 2, wanted[1] - 2, wanted[2] + 1, 255];
        assert!(is_the_material(near, wanted, false));
    }
    // A surface that is cut away is empty on both.
    assert!(is_the_material(empty, empty, false));
}

#[test]
fn the_mean_of_a_block_is_taken_channel_by_channel() {
    assert_eq!(mean(&[10, 20, 30, 40, 30, 40, 50, 60]), [20, 30, 40, 50]);
    assert_eq!(mean(&[]), [0; 4]);
}

#[test]
fn a_block_of_the_cpus_shader_is_that_part_of_its_picture() {
    let grain = shade::GrainCache::default();
    let scene = SurfaceScene {
        window_offset: [13.0, 41.0],
        ..SurfaceScene::default()
    };
    let size = [90_u32, 70];
    for material in [
        Material::Leather,
        Material::Aluminium,
        Material::BlueJeans,
        Material::Vellum,
    ] {
        let params = MaterialParams::of(material);
        with_shader(&grain, material, size, 1.0, &params, &scene, |shader| {
            let picture = shader.render();
            // Over the edges of tiles, and inside one.
            for (at, part) in [([0, 0], [90, 70]), ([25, 30], [40, 9]), ([50, 60], [8, 8])] {
                let wanted: Vec<u8> = (at[1]..at[1] + part[1])
                    .flat_map(|y| {
                        let row = (y * 90 + at[0]) * 4;
                        picture[row..row + part[0] * 4].iter().copied()
                    })
                    .collect();
                assert_eq!(
                    shader.block(at, part),
                    wanted,
                    "{material:?}, {part:?} at {at:?}"
                );
            }
        });
    }
}
