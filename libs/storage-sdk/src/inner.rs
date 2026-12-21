//! The engine values behind the handles.
//!
//! With the engine they are the types of the modules `client`, `drive`, `space`, `folder` and `link`.
//! Without it each is an empty type: a handle never holds one, because no call makes a handle.

pub(crate) use crate::cancel::CancelInner;

#[cfg(feature = "engine")]
pub(crate) use crate::{
    client::ClientInner,
    drive::DriveInner,
    folder::FolderInner,
    link::SharedLinkInner,
    space::{LogInner, SpaceInner},
};

#[cfg(not(feature = "engine"))]
pub(crate) struct ClientInner;
#[cfg(not(feature = "engine"))]
pub(crate) struct DriveInner;
#[cfg(not(feature = "engine"))]
pub(crate) struct FolderInner;
#[cfg(not(feature = "engine"))]
pub(crate) struct SpaceInner;
#[cfg(not(feature = "engine"))]
pub(crate) struct LogInner;
#[cfg(not(feature = "engine"))]
pub(crate) struct SharedLinkInner;
