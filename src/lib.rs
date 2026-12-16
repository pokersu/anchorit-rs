pub mod alignment;
pub mod locate;
pub mod markdown;
pub mod model;
pub mod normalize;
pub mod sequence;

#[cfg(feature = "annotate")]
pub mod annotate;
#[cfg(feature = "annotate")]
pub mod engine;
#[cfg(feature = "annotate")]
pub mod range_ops;
#[cfg(feature = "annotate")]
pub mod resolve;

#[cfg(feature = "backend")]
pub mod backend;

#[cfg(feature = "ffi")]
pub mod ffi;

pub use alignment::{Alignment, AlignmentStats, Fragment, FragmentType};
