//! The questions and answers of the verbs, one file for each range of the plan. A question has the name of its verb, its answer the same name
//! with `Answer` behind it: [`PackPut`] and [`PackPutAnswer`].

pub mod data;
pub mod session;
pub mod space;

pub use data::*;
pub use session::*;
pub use space::*;
