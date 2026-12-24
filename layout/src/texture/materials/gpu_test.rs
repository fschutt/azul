//! What a finished picture is judged by: where it is looked at, and what is
//! the material and what is not. (The draw itself, over a GL that does wrong:
//! `tests/a_material_the_gpu_draws_is_never_black.rs`; on a GPU:
//! `material_gpu_tests` in `azul-dll`.)

use super::*;

/// The block a surface of `size` at `origin` in the window is looked at in.
fn block(size: [usize; 2], origin: [i32; 2], shape: Option<&ShapeField>) -> Block {
    let block = Block::of(size, origin, shape).expect("there is something to look at");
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
        let block = block([400, 300], origin, None);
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

#[test]
fn a_shape_is_looked_at_where_there_is_most_of_it() {
    let size = [120_usize, 90];
    // A ring round nothing, a stroke on the right, one pixel of a corner.
    let ring = |x: usize, y: usize| {
        let from_middle = (x as f32 - 60.0).hypot(y as f32 - 45.0);
        (30.0..42.0).contains(&from_middle)
    };
    let stroke = |x: usize, _: usize| (110..113).contains(&x);
    let corner = |x: usize, y: usize| x == 119 && y == 89;
    let shapes: [&dyn Fn(usize, usize) -> bool; 3] = [&ring, &stroke, &corner];
    for (index, inside) in shapes.into_iter().enumerate() {
        let field = ShapeField::from_mask(size[0], size[1], 1.0, inside);
        let block = block(size, [0, 0], Some(&field));
        let covered = (0..block.size[1])
            .flat_map(|y| (0..block.size[0]).map(move |x| (x, y)))
            .filter(|(x, y)| inside(block.at[0] + x, block.at[1] + y))
            .count();
        let least = [40, 20, 1][index];
        assert!(covered >= least, "shape {index}: {covered} px of it in {block:?}");
    }
}

#[test]
fn a_surface_its_shape_cuts_away_is_not_looked_at() {
    let nothing = ShapeField::from_mask(60, 40, 1.0, |_, _| false);
    assert_eq!(Block::of([60, 40], [0, 0], Some(&nothing)), None);
}

#[test]
fn a_surface_smaller_than_the_block_is_looked_at_whole() {
    let block = block([3, 1], [30, 31], None);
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
}

#[test]
fn a_picture_without_any_light_is_black_however_dark_the_material() {
    // So dark that the mean alone would let black pass.
    let dark = [6, 5, 5, 255];
    assert!(is_the_material([0, 0, 0, 255], dark, false));
    assert!(is_black(&[0, 0, 0, 255, 0, 0, 0, 0]) && !is_black(&[0, 0, 0, 255, 0, 1, 0, 255]));
}

#[test]
fn a_surface_that_covers_a_part_of_the_block_is_judged_by_that_part() {
    for covered in [32_u8, 64, 128, 200] {
        // Premultiplied: a bright leather under the shape's edge.
        let light = |of: u8| (u16::from(of) * u16::from(covered) / 255) as u8;
        let wanted = [light(232), light(237), light(244), covered];
        let nearly = covered + covered / 16;
        assert!(is_the_material([wanted[0], wanted[1], wanted[2], nearly], wanted, false));
        assert!(!is_the_material([0; 4], wanted, false), "nothing for {wanted:?}");
        assert!(!is_the_material([0, 0, 0, covered], wanted, false), "black for {wanted:?}");
    }
}

#[test]
fn a_driver_is_given_up_for_what_it_cannot_do_and_not_for_what_it_had_no_room_for() {
    for passes in [
        DrawFault::NoName,
        DrawFault::Upload(gl::OUT_OF_MEMORY),
        DrawFault::Gl(gl::OUT_OF_MEMORY),
    ] {
        assert!(!passes.will_last(), "{passes:?}");
    }
    for lasts in [
        DrawFault::Upload(gl::INVALID_VALUE),
        DrawFault::Gl(gl::INVALID_OPERATION),
        DrawFault::Framebuffer(gl::FRAMEBUFFER_UNSUPPORTED),
        DrawFault::NotTheMaterial {
            drawn: [0, 0, 0, 255],
            wanted: [232, 237, 244, 255],
        },
    ] {
        assert!(lasts.will_last(), "{lasts:?}");
    }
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
