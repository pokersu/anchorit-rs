pub mod core;
pub mod locate;
pub mod model;

#[cfg(feature = "annotate")]
pub mod annotate;

#[cfg(feature = "ffi")]
pub mod ffi;

pub use core::alignment::{Alignment, AlignmentStats, Fragment, FragmentType};
