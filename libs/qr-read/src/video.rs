//! A frame of azul's camera as a picture to read (feature `azul`).

use azul::{image::RawImageFormat, video::VideoFrame};

use crate::frame::{Luma, Order};

impl Luma {
    /// The grey picture of a frame of the camera, see [`Luma::of`]. `None` as well for a form of the bytes that no camera gives today.
    #[must_use]
    pub fn of_video(frame: &VideoFrame) -> Option<Luma> {
        let order = match frame.format {
            RawImageFormat::RGBA8 => Order::Rgba,
            RawImageFormat::BGRA8 => Order::Bgra,
            // an NV12 frame begins with its brightness, whatever its colours mean
            RawImageFormat::NV12Rec601Video | RawImageFormat::NV12Rec601Full | RawImageFormat::NV12Rec709Video | RawImageFormat::NV12Rec709Full => Order::Grey,
            _ => return None,
        };
        Luma::of(frame.bytes.as_ref(), frame.width as usize, frame.height as usize, order)
    }
}
