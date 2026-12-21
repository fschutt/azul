use super::*;

/// Sensor and screen, as the phones have them: the back sensor at 90 and the front one at 270 on
/// nearly all of them, tablets with 0, a few phones with the back sensor at 270.
#[test]
fn a_picture_is_upright_however_the_phone_is_held() {
    // (sensor, screen at 0, 90, 180, 270)
    for (sensor, back) in [
        (90, [1, 0, 3, 2]),
        (270, [3, 2, 1, 0]),
        (0, [0, 3, 2, 1]),
        (180, [2, 1, 0, 3]),
    ] {
        for (i, quarters) in back.into_iter().enumerate() {
            let display = i32::try_from(i).unwrap() * 90;
            assert_eq!(upright_quarters(sensor, display, false), quarters, "back {sensor} at {display}");
        }
    }
    for (sensor, front) in [
        (270, [3, 0, 1, 2]),
        (90, [1, 2, 3, 0]),
        (0, [0, 1, 2, 3]),
    ] {
        for (i, quarters) in front.into_iter().enumerate() {
            let display = i32::try_from(i).unwrap() * 90;
            assert_eq!(upright_quarters(sensor, display, true), quarters, "front {sensor} at {display}");
        }
    }
    assert_eq!(upright_quarters(i32::MIN, i32::MAX, true) & !3, 0, "a nonsense angle is still one");
}

#[test]
fn the_camera_of_the_asked_side_opens() {
    use CameraFacing::{Back, External, Front};
    let phone = [Some(Back), Some(Front), Some(Back), None];
    assert_eq!(choose_camera(&phone, Front, 0), Some(1));
    assert_eq!(choose_camera(&phone, Back, 0), Some(0));
    assert_eq!(choose_camera(&phone, Back, 1), Some(2), "the second back camera");
    assert_eq!(choose_camera(&phone, Front, 5), Some(1), "there is only one");
    assert_eq!(choose_camera(&phone, External, 0), Some(0), "none outside: the first");
    assert_eq!(choose_camera(&[Some(Front)], Back, 0), Some(0), "a tablet with one camera");
    assert_eq!(choose_camera(&[], Back, 0), None);
}

#[test]
fn a_capture_covers_what_is_wanted_with_a_size_the_camera_has() {
    let sizes = [(1920, 1080), (640, 480), (1280, 720), (4032, 3024), (0, 0)];
    assert_eq!(capture_size(&sizes, (640, 480)), (640, 480));
    assert_eq!(capture_size(&sizes, (800, 400)), (1280, 720));
    assert_eq!(capture_size(&sizes, (2400, 1080)), (1920, 1080), "a whole screen's tile");
    assert_eq!(capture_size(&sizes[1..3], (1920, 1080)), (1280, 720), "nothing covers it");
    assert_eq!(capture_size(&[], (320, 240)), (320, 240));
}

#[test]
fn a_frame_is_read_by_its_strides_and_never_past_its_planes() {
    // 2 x 2 with a padded row; the chroma samples lie two bytes apart, as phones deliver them.
    let luma = [100, 200, 9, 9, 100, 200];
    let planes = |luma| {
        [
            YuvPlane { bytes: luma, row: 4, sample: 1 },
            YuvPlane { bytes: &[128, 9], row: 2, sample: 2 },
            YuvPlane { bytes: &[128], row: 2, sample: 2 },
        ]
    };
    let mut out = vec![1, 2, 3];
    assert!(yuv_to_rgba(planes(&luma), 2, 2, &mut out));
    assert_eq!(out[..8], [100, 100, 100, 255, 200, 200, 200, 255]);
    assert_eq!(out.len(), 16);
    assert!(!yuv_to_rgba(planes(&luma[..5]), 2, 2, &mut out), "the last sample is missing");
}
