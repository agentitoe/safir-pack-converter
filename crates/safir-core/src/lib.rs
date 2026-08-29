//! Core conversion engine for Safir Pack Converter.
//!
//! Pipeline (spec section 35): Input → Detection → Parsing → Normalization →
//! Intermediate representation → conversion → optimization → generation → validation → output.

pub mod analyzer;
pub mod animation_pipeline;
pub mod bedrock;
pub mod cache;
pub mod engine;
pub mod error;
pub mod geyser;
pub mod ir;
pub mod logging;
pub mod model_converter;
pub mod optimizer;
pub mod pack;
pub mod texture_pipeline;
pub mod util;
pub mod validator;

pub use engine::{ConversionOptions, ConversionReport, Engine};
pub use error::{Diagnostic, Diagnostics, Result, SafirError};
pub use logging::init as init_logging;
pub use pack::PackContext;
